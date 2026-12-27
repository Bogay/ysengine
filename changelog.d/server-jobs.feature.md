**Background jobs in gay-server.** `app.yaml` `jobs:` lists functions of `main.ys` that run apart
from any request, kept in the app's own database: `job('name' args)` adds one (also inside a
`sql-batch`, so the job and the data go in together), and it is tried again after an error, a missed
deadline or a crash. `job-get` tells how it is doing, `done:` names a function for its end, and
`gay-server jobs <app>` lists, retries and cancels them
([docs/server-jobs.md](docs/server-jobs.md)). On Cloudflare Workers they run too, kept in D1 and started
by a queue.
