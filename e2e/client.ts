import { readFileSync } from "node:fs";

import { Secret, TOTP } from "otpauth";

import type { AppSetUp } from "../src/api/types/AppSetUp.ts";
import type { SecondHalf } from "../src/api/types/SecondHalf.ts";

const STEP = 30_000;

/** Somebody's authenticator app. */
export class AuthenticatorApp {
  readonly #totp: TOTP;
  #last = 0;

  constructor(key: string) {
    this.#totp = new TOTP({ secret: Secret.fromBase32(key.replaceAll(/\s/g, "")) });
  }

  /** A code that has not been used. The server takes the next one too, so there are two at a time. */
  code(): string {
    const now = Math.floor(Date.now() / STEP);
    this.#last = Math.max(now, this.#last + 1);
    if (this.#last > now + 1) throw new Error("There is no unused code. Use somebody else");
    return this.#totp.generate({ timestamp: this.#last * STEP });
  }
}

type Cookie = {
  name: string;
  value: string;
  domain: string;
  path: string;
  expires: number;
  httpOnly: boolean;
  secure: boolean;
  sameSite: "Strict";
};

/** Talks to the admin API the way the interface does, to prepare what tests look at. */
export class Client {
  #cookies = new Map<string, string>();
  #app: AuthenticatorApp | undefined;
  readonly #base: string;

  constructor(base: string) {
    this.#base = base;
  }

  /** Goes on with a session that `state` was saved of. */
  static saved(base: string, file: string): Client {
    const client = new Client(base);
    const { cookies } = JSON.parse(readFileSync(file, "utf8")) as { cookies: Cookie[] };
    for (const { name, value } of cookies) client.#cookies.set(name, value);
    return client;
  }

  /** The session, in the format of Playwright's `storageState`. */
  state(): { cookies: Cookie[]; origins: [] } {
    const cookies = [...this.#cookies].map(([name, value]) => ({
      name,
      value,
      domain: new URL(this.#base).hostname,
      path: "/",
      expires: -1,
      httpOnly: true,
      secure: false,
      sameSite: "Strict" as const,
    }));
    return { cookies, origins: [] };
  }

  /** The app that was set up with the first login. */
  get app(): AuthenticatorApp {
    if (!this.#app) throw new Error("There was no first login");
    return this.#app;
  }

  /** Finishes the first login of somebody whose password was right. */
  async setUpApp({ is_new }: SecondHalf): Promise<void> {
    if (!is_new) throw new Error("There is a second factor already");
    const { key } = await this.post<AppSetUp>("/session/new-factor/app");
    this.#app = new AuthenticatorApp(key);
    await this.put("/session/new-factor/app", { code: this.#app.code() });
    await this.post("/session/new-factor");
  }

  async request<T>(method: string, path: string, body?: unknown): Promise<T> {
    const headers: Record<string, string> = {
      "X-Requested-With": "admin",
      Cookie: [...this.#cookies].map(([name, value]) => `${name}=${value}`).join("; "),
    };
    let content: BodyInit | undefined;
    if (body instanceof FormData) {
      content = body;
    } else if (body !== undefined) {
      headers["Content-Type"] = "application/json";
      content = JSON.stringify(body);
    }
    const response = await fetch(`${this.#base}/api${path}`, { method, headers, body: content });
    for (const cookie of response.headers.getSetCookie()) {
      const [pair = ""] = cookie.split(";");
      const split = pair.indexOf("=");
      const [name, value] = [pair.slice(0, split), pair.slice(split + 1)];
      if (value) this.#cookies.set(name, value);
      else this.#cookies.delete(name);
    }
    const text = await response.text();
    if (!response.ok) throw new Error(`${method} ${path}: ${response.status} ${text}`);
    return (text ? JSON.parse(text) : undefined) as T;
  }

  get = <T>(path: string) => this.request<T>("GET", path);
  post = <T = void>(path: string, body: unknown = {}) => this.request<T>("POST", path, body);
  put = <T = void>(path: string, body: unknown = {}) => this.request<T>("PUT", path, body);
}
