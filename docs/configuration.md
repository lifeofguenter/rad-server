# Configuration

reoxide Ad Server needs Postgres 18, Redis 8, and a bucket on S3 or compatible storage with a CDN in front.
Every setting is a variable, or an option of `reoxide-server serve` (see `--help`):

| Variable | |
|---|---|
| `DATABASE_URL` | Postgres. Required. |
| `DATABASE_PASSWORD` | Takes the place of the password in `DATABASE_URL`. |
| `REDIS_URL` | Redis. Required. Counts are in Redis for up to a minute, so turn persistence on. |
| `REDIS_PASSWORD` | Takes the place of the password in `REDIS_URL`. |
| `SECRET` | Signs delivery URLs and encrypts the keys of authenticator apps and of MaxMind. Required, at least 32 characters, the same on all servers. |
| `DELIVERY_URL` | Public address of the ad server, as used in tags. Required. |
| `FILES_URL` | Public address of the bucket, usually a CDN. Required, and never the host of the admin. |
| `S3_BUCKET` | Bucket for uploaded files. Required. Only for this installation, as unused files are deleted. |
| `AWS_REGION` | Region of the bucket, `us-east-1` by default. |
| `AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY` | Not needed if the server has a role. |
| `AWS_ENDPOINT_URL` | For storage that is compatible with S3, but not from AWS. |
| `ADMIN_URL` | Public address of the admin, if it has a host name of its own. No ads are served there. |
| `LISTEN` | `0.0.0.0:8080` by default. |
| `TRUSTED_PROXIES` | Networks whose `X-Forwarded-For` header is believed, separated by commas. |
| `GEOIP_DATABASES` | Your own MaxMind databases (`.mmdb`), separated by commas. Replaced files are picked up within 5 minutes. See [Places](#places). |
| `SMTP_URL` | For example `smtps://user@mail.example.com`. Without it no email is sent. |
| `SMTP_PASSWORD` | Takes the place of the password in `SMTP_URL`. |
| `SMTP_FROM` | Sender of all emails, such as `Ad Operations <ads@example.com>`. It replaces the sender under Settings, Email. Replies to emails in the name of a manager still reach the manager. |
| `MAXMIND_ACCOUNT_ID`, `MAXMIND_LICENSE_KEY` | An account at MaxMind, both or neither. It replaces the one under Settings, Geotargeting. See [Places](#places). |
| `STORE_INTERVAL` | Seconds until counts move from Redis to Postgres and show up in statistics. 60 by default. |
| `ROLES` | `delivery,admin,maintenance` by default. Split them to run several servers. |

Pass passwords in their own variables rather than in a URL. A secret store or CI hides a secret by
its value, and a URL built around it is no longer recognized as one.

Before the first start, and after each update, run `reoxide-server migrate`.

## The first administrator

As long as there is none, the server logs a link when it starts. It opens the setup in the browser,
works for a day, and only until there is an administrator. Restart the server for a new one.

To do it without a browser, run `reoxide-server create-admin --username admin --email admin@example.com`.
It asks for the password twice, unless `ADMIN_PASSWORD` is set. It never prints one, as logs may keep
what a program writes.

## Logging in

Everybody needs a second factor: a passkey or an authenticator app. They set it up at the first login,
and get recovery codes.

- Passkeys belong to the host name of the admin, and need HTTPS or `localhost`. They are not offered
  otherwise, and stop working when the host name changes.
- A new `SECRET` makes all authenticator apps useless. Passkeys and recovery codes still work. The
  license key of MaxMind has to be entered again.
- Administrators reset the second factor of others under "User access". For an administrator who is
  locked out, run `reoxide-server reset-second-factor --username admin`.

## Files

Uploaded files are only in the bucket. Browsers load them from `FILES_URL`, never from this server.
Their names contain a hash and they are sent with a cache time of a year: a new image gets a new
address, and what is cached stays right.

- The server needs `s3:GetObject`, `s3:PutObject`, `s3:DeleteObject` and `s3:ListBucket`. It deletes
  files that no banner has used for a day.
- Images can have 20 MB, videos and HTML5 archives 100 MB. A proxy in front has to let them through.
- The system needs CA certificates (package `ca-certificates` in slim containers).
- The CDN should ignore query strings when it caches, as HTML5 ads get their click address in one.
- The CDN has to send `Access-Control-Allow-Origin: *`, or HTML5 ads cannot load their own fonts.
- The CDN should also send these headers, so that uploaded pages have no rights if somebody opens them
  directly:

  ```
  X-Content-Type-Options: nosniff
  Content-Security-Policy: sandbox allow-scripts allow-forms allow-popups allow-popups-to-escape-sandbox allow-top-navigation-by-user-activation
  ```

## Places

Rules about countries, cities and the like need a database, and are only offered if there is one:

1. Create a free account at [MaxMind](https://www.maxmind.com/en/geolite2/signup), and a license key in it.
2. As an administrator, enter the account ID and the key under Settings, Geotargeting, or start the
   server with `MAXMIND_ACCOUNT_ID` and `MAXMIND_LICENSE_KEY`. A key in the settings is stored
   encrypted; one from the environment is not stored.

The server downloads GeoLite2 City at once and looks for a newer one every day. It needs HTTPS to
`download.maxmind.com` and to where that leads. The database is in the bucket, encrypted, for all servers.

Databases with organisations or connection types are not free. Put their files into `GEOIP_DATABASES`.
[geoipupdate](https://github.com/maxmind/geoipupdate) keeps them up to date. In a container, mount the
folder they are in, not the files: a file mounted by itself stays the old one when it is replaced.

## Proxy

Put a proxy with HTTPS in front. Browsers only send cookies from other websites over HTTPS, and
limits per viewer and conversions depend on them.

Set `TRUSTED_PROXIES` to the addresses of the proxy. Otherwise every viewer seems to have the address
of the proxy, and rules about places and IP addresses match everybody or nobody.

## Stopping

On `SIGTERM` the server stops taking requests and gives open ones 5 seconds. Then it stores the
events it still holds: in Redis, or, if Redis does not answer within 2 seconds, straight in Postgres.
Allow at least 10 seconds before the server is killed (`terminationGracePeriodSeconds`,
`stop_grace_period`). If Redis stored a batch but its answer did not arrive in time, that batch is
counted twice.

## Health

- `/healthz/liveness` answers `ok` as long as the server runs. The image checks itself with
  `reoxide-server healthcheck`, which calls it on `LISTEN`. Use it for a liveness probe.
- `/healthz/readiness` answers `{"redis": true, "database": true, "storage": true}`, with status 200,
  or 503 with `false` for whatever does not answer. Use it for monitoring. Ads are still served from
  memory while Postgres and Redis are away, so a load balancer that takes servers out on it stops
  ads that could have been served.

`/healthz/readiness` waits at most a second for each, and a request waits at most 5 seconds for a
connection to Postgres. With reverse lookups on, a request from a new address waits at most 5
seconds for its host name.
