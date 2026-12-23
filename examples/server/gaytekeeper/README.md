# GAYtekeeper, a merge queue on gay-server

A merge queue for one GitHub repository. GitHub's own needs an organisation; this one works on a
personal account too. It keeps the base branch green when several pull requests are ready at once:
each is tested on top of the newest base branch before it merges.

Label a pull request `merge-queue` and it waits its turn. The first in line is then:

1. squashed onto the newest `main` on a branch of its own, `mq/pr-<number>`, where CI runs;
2. merged when CI is green, as a squash of exactly the commit you labelled;
3. taken out of the queue when it conflicts, CI is red or slow, or new commits were pushed after
   the label. A comment says why, and the label comes off; put it back to try again.

When `main` moves during the test, the test starts again on the new `main`. Taking the label off,
or closing the pull request, takes it out. The app's page, `/`, shows the queue and the last 20
results to anyone who has the address.

```bash
cargo build --release -p gay-server
target/release/gay-server test examples/server/gaytekeeper --db   # the webhook
node tests/server/gaytekeeper.e2e.mjs                             # the whole queue, with a fake GitHub
```

## How it works

GitHub's webhook only writes a row in the queue. A cron run each minute does the rest, one step at
a time, by looking at what is so on GitHub now, so a run that is cut short is picked up by the
next. One run holds the queue at a time. An empty queue asks GitHub nothing.

## Setting it up

You need a Cloudflare account and admin rights on the repository.

### 1. Let CI run on the queue's branches

The workflow with your required check must run on a push to `mq/**`:

```yaml
on:
  push:
    branches: [main, "mq/**"]
```

This repository's `.github/workflows/ci.yml` has it. The merge itself is made on
`mq-scratch/pr-<number>`, which exists for a moment: leave that one out.

### 2. Give it access to GitHub

The short way is a [fine-grained personal access token](https://github.com/settings/personal-access-tokens/new)
for this repository only, with read and write access to **Contents**, **Pull requests**, **Issues**
and **Workflows** (the last for pull requests that change a workflow). What it does then shows
under your name. A public repository's checks can be read without a permission for them.

Or make a [GitHub App](https://github.com/settings/apps/new), so it comments and merges under its
own name, and a private repository's checks can be read:

- Give it those four permissions and **Checks**, read only. Turn its own webhook off (step 4 makes
  one on the repository).
- Generate a private key, which downloads a `.pem` file, and note the App ID.
- Install it on the repository. The installation's id is the number at the end of its settings
  page's address.

### 3. Deploy it

```bash
rustup target add wasm32-unknown-unknown
target/release/gay-server build examples/server/gaytekeeper --target workers \
  --out out/gaytekeeper --var GITHUB_REPO=Bogay/ysengine
cd out/gaytekeeper
npx wrangler deploy                       # makes the Worker and its D1 database
openssl rand -hex 32                      # a webhook secret: keep it for step 4
npx wrangler secret put WEBHOOK_SECRET
npx wrangler secret put GH_TOKEN          # with a token, or with an app these three:
npx wrangler secret put GITHUB_APP_ID
npx wrangler secret put GITHUB_INSTALLATION_ID
npx wrangler secret put GITHUB_APP_KEY < the-key.pem
```

Until the secrets are there, the webhook answers 500 and the queue stays empty.

### 4. Add the webhook and the label

- In the repository's settings, under Webhooks, add one: the Worker's address with `/webhook`,
  content type `application/json`, the secret from step 3, and only the **Pull requests** event.
  Its first delivery, a ping, should answer 200.
- Make a label named `merge-queue`.

Try it on a small pull request first. Rulesets need no change: GAYtekeeper merges as GitHub's
merge button does, and pushes nothing to `main` itself. If a ruleset asks for a review or a check
on the pull request, that still holds, and a merge it refuses is taken out of the queue.

## Settings

Set them with `--var` in step 3, or in `[vars]` of the `wrangler.toml` it writes. `WEBHOOK_SECRET`,
`GH_TOKEN` and `GITHUB_APP_KEY` are the app's `secrets:` (app.yaml): it holds a handle for each, and
the server sends the token to GitHub's API alone.

| Key | Default | Meaning |
|---|---|---|
| `GITHUB_REPO` | | The repository, `owner/name`. |
| `BASE_BRANCH` | `main` | The branch it merges into. |
| `QUEUE_LABEL` | `merge-queue` | The label that queues a pull request. |
| `REQUIRED_CHECKS` | `check` | The checks (job names) that must be green, separated by commas. |
| `TEST_MINUTES` | `90` | How long they may take. |
| `WEBHOOK_SECRET` | | Secret: what GitHub signs the webhook with. |
| `GH_TOKEN` | | Secret: the personal access token. |
| `GITHUB_APP_ID`, `GITHUB_INSTALLATION_ID`, `GITHUB_APP_KEY` | | The app, in place of a token. The key (a secret) is the `.pem` file's text. |

## Limits

- **The label is the approval.** Anyone who can label a pull request can merge with it: on a
  personal repository its collaborators, in an organisation everyone with the triage role. It asks
  for no review of its own, as nobody can approve their own pull request.
- Labelling a pull request from a fork runs its code in your CI as a push, with the secrets a push
  gets. Read it before you label it.
- It tests one pull request at a time, so a queue takes as long as its CI runs added up.
- A label it never hears of (the Worker was down) queues nothing. Take the label off and add it.
- GitHub is asked for `main` right before the merge. A push by hand in the second between the two
  is merged onto untested.
