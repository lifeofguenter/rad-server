import { execFileSync, spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { once } from "node:events";
import { createWriteStream, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { request as forward } from "node:http";
import { createServer as createSecureServer } from "node:https";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { GenericContainer, type StartedTestContainer, Wait } from "testcontainers";

import { ADMIN, seed } from "./seed.ts";

export const ACCOUNTS = "test-results/accounts";

const STORAGE = { bucket: "ads", id: "test-access", secret: "test-secret-key" };
const BINARY = process.env.REOXIDE_SERVER ?? "target/debug/reoxide-server";

export async function freePort(): Promise<number> {
  const server = createServer().listen(0, "127.0.0.1");
  await once(server, "listening");
  const address = server.address();
  server.close();
  if (!address || typeof address === "string") throw new Error("There is no free port");
  return address.port;
}

async function run(args: string[], env: NodeJS.ProcessEnv) {
  const child = spawn(BINARY, args, { env, stdio: ["ignore", "ignore", "inherit"] });
  const [code] = (await once(child, "exit")) as [number | null];
  if (code !== 0) throw new Error(`${BINARY} ${args[0]} ended with ${code}`);
}

async function waitFor(url: string, isRunning: () => boolean) {
  for (const started = Date.now(); Date.now() - started < 30_000; ) {
    if (!isRunning()) throw new Error("The server stopped. See test-results/server.log");
    const response = await fetch(url).catch(() => null);
    if (response?.ok) return;
    await new Promise((done) => setTimeout(done, 100));
  }
  throw new Error(`${url} does not answer`);
}

/**
 * Puts HTTPS in front of the server, as in production. Browsers only send cookies from one website
 * to another over HTTPS, and counting sales after a click depends on those.
 */
async function startProxy(port: number, target: number) {
  const directory = mkdtempSync(join(tmpdir(), "reoxide-e2e-"));
  const [key, cert] = [join(directory, "key.pem"), join(directory, "cert.pem")];
  const subject = ["-subj", "/CN=localhost", "-addext", "subjectAltName=DNS:localhost,IP:127.0.0.1"];
  const algorithm = ["-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:prime256v1", "-nodes"];
  const files = ["-keyout", key, "-out", cert];
  execFileSync("openssl", ["req", "-x509", ...algorithm, ...files, "-days", "2", ...subject], { stdio: "ignore" });
  const options = { key: readFileSync(key), cert: readFileSync(cert) };
  rmSync(directory, { recursive: true });
  const proxy = createSecureServer(options, (incoming, outgoing) => {
    const { method, url: path, headers } = incoming;
    const onward = forward({ host: "127.0.0.1", port: target, method, path, headers }, (answer) => {
      outgoing.writeHead(answer.statusCode ?? 502, answer.headers);
      answer.pipe(outgoing);
    });
    onward.on("error", () => outgoing.destroy());
    incoming.pipe(onward);
  });
  proxy.listen(port, "127.0.0.1");
  await once(proxy, "listening");
  return proxy;
}

/** A bucket that everybody can read, also from pages without an origin, as through a CDN. */
async function createBucket(storage: StartedTestContainer) {
  const { bucket, id, secret } = STORAGE;
  const policy = {
    Version: "2012-10-17",
    Statement: [
      { Effect: "Allow", Principal: { AWS: ["*"] }, Action: ["s3:GetObject"], Resource: [`arn:aws:s3:::${bucket}/*`] },
    ],
  };
  const rule = "<AllowedOrigin>*</AllowedOrigin><AllowedMethod>GET</AllowedMethod>";
  const cors = `<CORSConfiguration><CORSRule>${rule}</CORSRule></CORSConfiguration>`;
  const checksum = createHash("md5").update(cors).digest("base64");
  const curl = ["curl", "-sf", "--aws-sigv4", "aws:amz:us-east-1:s3", "--user", `${id}:${secret}`, "-X", "PUT"];
  const put = async (path: string, ...options: string[]) => {
    const { exitCode, output } = await storage.exec([...curl, ...options, `http://127.0.0.1:9000/${path}`]);
    if (exitCode !== 0) throw new Error(`${path}: ${output}`);
  };
  await put(bucket);
  await put(`${bucket}?policy`, "--data", JSON.stringify(policy));
  await put(`${bucket}?cors`, "-H", `content-md5: ${checksum}`, "--data", cors);
}

/** A month of numbers for the statistics. No API creates them for days that are over. */
async function addStatistics(postgres: StartedTestContainer) {
  const sql = `
    INSERT INTO ad_stats (interval_start, campaign_id, banner_id, zone_id, requests, impressions, clicks, revenue,
                          priced)
    SELECT hour, campaign_id, banner, zone, 140 + banner, 100 + banner, 2, 0.31, true
    FROM generate_series(date_trunc('hour', now()) - interval '30 days',
                         date_trunc('hour', now()) - interval '1 hour', interval '1 hour') AS hour
    CROSS JOIN (VALUES (1, 1), (2, 1), (3, 3)) AS pairs (banner, zone)
    JOIN banners ON banners.id = banner
    ON CONFLICT DO NOTHING`;
  const { exitCode, output } = await postgres.exec(["psql", "-U", "postgres", "-d", "reoxide", "-c", sql]);
  if (exitCode !== 0) throw new Error(output);
}

/** Starts a server, and answers how to stop it and what it has logged so far. */
export async function startServer(env: NodeJS.ProcessEnv, name: string) {
  await run(["migrate"], env);
  mkdirSync("test-results", { recursive: true });
  const file = createWriteStream(`test-results/${name}.log`);
  const server = spawn(BINARY, ["serve"], { env, stdio: ["ignore", "pipe", "pipe"] });
  let log = "";
  for (const output of [server.stdout, server.stderr]) {
    output.pipe(file);
    output.on("data", (part: Buffer) => (log += part.toString()));
  }
  const isRunning = () => server.exitCode === null && server.signalCode === null;
  const stop = async () => {
    if (!isRunning()) return;
    server.kill();
    await once(server, "exit");
  };
  try {
    await waitFor(`${env.ADMIN_URL}/healthz/liveness`, isRunning);
  } catch (error) {
    await stop();
    throw error;
  }
  return { stop, log: () => log };
}

/** Databases of installations that nobody has set up yet. Tests that fail get another one. */
export const EMPTY = ["empty_0", "empty_1"];

export default async function setup() {
  for (const [file, command] of [
    [BINARY, "cargo build"],
    ["crates/webui/dist/index.html", "npm run build"],
  ] as const) {
    if (!existsSync(file)) throw new Error(`${file} is missing. Run: ${command}`);
  }
  const [postgres, redis, storage, port, securePort, filesPort] = await Promise.all([
    new GenericContainer("postgres:18-alpine")
      .withEnvironment({ POSTGRES_PASSWORD: "test", POSTGRES_DB: "reoxide" })
      .withExposedPorts(5432)
      // It starts twice: the first time only to create the database.
      .withWaitStrategy(Wait.forLogMessage(/ready to accept connections/, 2))
      .start(),
    new GenericContainer("redis:8-alpine").withExposedPorts(6379).start(),
    new GenericContainer("rustfs/rustfs:1.0.7")
      .withEnvironment({ RUSTFS_ADDRESS: ":9000", RUSTFS_ACCESS_KEY: STORAGE.id, RUSTFS_SECRET_KEY: STORAGE.secret })
      .withCommand(["/data"])
      .withExposedPorts(9000)
      .withWaitStrategy(Wait.forHttp("/health/ready", 9000))
      .start(),
    freePort(),
    freePort(),
    freePort(),
  ]);
  // Ads come from another host than the pages they are on, which are on localhost.
  const admin = `http://localhost:${port}`;
  const delivery = `https://127.0.0.1:${securePort}`;
  const env = {
    PATH: process.env.PATH,
    DATABASE_URL: `postgres://postgres:test@${postgres.getHost()}:${postgres.getMappedPort(5432)}/reoxide`,
    REDIS_URL: `redis://${redis.getHost()}:${redis.getMappedPort(6379)}`,
    SECRET: "only-used-by-the-browser-tests-0123456789",
    LISTEN: `127.0.0.1:${port}`,
    ADMIN_URL: admin,
    DELIVERY_URL: delivery,
    FILES_URL: `https://127.0.0.1:${filesPort}/${STORAGE.bucket}`,
    S3_BUCKET: STORAGE.bucket,
    AWS_ENDPOINT_URL: `http://${storage.getHost()}:${storage.getMappedPort(9000)}`,
    AWS_ACCESS_KEY_ID: STORAGE.id,
    AWS_SECRET_ACCESS_KEY: STORAGE.secret,
    ADMIN_PASSWORD: ADMIN.password,
    // Tests wait for their statistics.
    STORE_INTERVAL: "1",
    RUST_LOG: "warn",
  };
  await createBucket(storage);
  await run(["migrate"], env);
  await run(["create-admin", "--username", ADMIN.username, "--email", "admin@example.com"], env);

  for (const name of EMPTY) await postgres.exec(["createdb", "-U", "postgres", name]);

  const server = await startServer(env, "server");
  const proxies = await Promise.all([
    startProxy(securePort, port),
    startProxy(filesPort, storage.getMappedPort(9000)),
  ]);
  const stop = async () => {
    for (const proxy of proxies) {
      proxy.closeAllConnections();
      proxy.close();
    }
    await server.stop();
    await Promise.all([postgres.stop(), redis.stop(), storage.stop()]);
  };
  try {
    const { seeded, people } = await seed(admin);
    process.env.E2E_SEEDED = JSON.stringify(seeded);
    await addStatistics(postgres);
    // Everybody is logged in, so that tests can start on any page.
    mkdirSync(ACCOUNTS, { recursive: true });
    for (const [kind, client] of Object.entries(people)) {
      writeFileSync(`${ACCOUNTS}/${kind}.json`, JSON.stringify(client.state()));
    }
  } catch (error) {
    await stop();
    throw error;
  }
  process.env.E2E_ADMIN = admin;
  process.env.E2E_ENV = JSON.stringify(env);
  // For requests by the tests themselves, which do not trust the proxy's certificate. The host of
  // the admin does not serve any ads.
  process.env.E2E_SERVER = `http://127.0.0.1:${port}`;
  return stop;
}
