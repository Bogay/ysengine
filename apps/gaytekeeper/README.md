# GAYtekeeper, a merge queue on gay-server

A merge queue for GitHub repositories. GitHub's own needs an organisation; this one works on a
personal account too. One GAYtekeeper serves [several repositories](#several-repositories), each with
a queue of its own. It keeps the base branch green when several pull requests are ready at once:
each is tested on top of the newest base branch before it merges.

It is used like Rust's [bors](https://bors.rust-lang.org/help), by comments. Write `gaytekeeper r+`
on a pull request and it waits its turn. The first in line is then:

1. squashed onto the newest `main` on a branch of its own, `mq/pr-<number>`, where CI runs;
2. merged when CI is green, as a squash of exactly the commit you approved;
3. taken out of the queue when it conflicts, CI is red or slow, or new commits were pushed after
   the `r+`. A comment says why.

When `main` moves during the test, the test starts again on the new `main`. Closing the pull
request takes it out.

The app's page, `/`, shows each repository's queue and last 20 results: each pull request's title,
how long its test has run, a link to its CI, and why one was dropped with a link to the log. It
reloads itself twice a minute. It only shows, and anyone who has the address can read it, the titles
of a private repository too.

`/queue.json` is the same for programs, such as a panel on the desktop: `now` in milliseconds, and in
`repos` each repository's `queue`, the next one first, and `done`, the newest first. A pull request has
its `pr`, `kind` (`merge` or `try`), `title`, `who` and `url`, and its `ci` once it has a run; in the
queue also its `state` (`waiting`, `testing`, `merging`, `left`) and when its test `started`, and in
`done` its `result` (`merged`, `passed`, `dropped`, `left`), the `reason` and when (`at`).

## Commands

| Command | What it does |
|---|---|
| `gaytekeeper r+` | Approves the newest commit and queues it. The answer names the commit. |
| `gaytekeeper r+ 1a2b3c4` | The same, only if that is still the newest commit (7 characters or more). |
| `gaytekeeper r+ p=5` | The same, with a priority: a higher one goes first, 0 is the usual one. |
| `gaytekeeper r+ after=0.8.0` | The same, but it waits until the repository has that release. |
| `gaytekeeper p=5` | Changes the priority of one in the queue. The one being tested is not interrupted. |
| `gaytekeeper r-` | Takes the approval back. |
| `gaytekeeper retry` | Tests the same commit again after its test, or its try, failed. |
| `gaytekeeper try` | Tests it on the newest `main` without merging, beside the queue. It works on a draft. |
| `gaytekeeper try cancel` | Stops the try. |

- A command is a line of a new comment that starts with the name; `@gaytekeeper` and
  `gaytekeeper:` work too. The first such line of a comment counts. Editing a comment does nothing.
- Only people with write access to the repository are heard. It asks GitHub at every command, and
  answers anyone else with a 😕 reaction.
- A 👍 or a comment is its answer. Without one it didn't hear you (GitHub or the Worker was down),
  so comment again.

## Waiting for a release

With `after=` a pull request is approved now and gets its turn later. The others go on meanwhile,
so a fix can still get in before a release that ten more wait for. Once the release is there, those
that waited are tested and merged one by one, by priority and then in the order they were queued.
Each run asks GitHub about up to three of the releases waited for.

- A release is there when it is published on GitHub, not as a draft, with the tag `v0.8.0` or
  `0.8.0`. The answer names the version and the newest release, so a mistyped one shows.
- New commits take it out of the queue, as always. The comment has the command with its `after=`.
- `r+` alone keeps the wait, and another `after=` replaces it. To drop it, `r-` and then `r+`.
- It takes one `after=`, and combines with `p=` and a commit. A `try` doesn't wait.

```bash
cargo build --release -p gay-server
target/release/gay-server test apps/gaytekeeper --db   # the webhook
node tests/server/gaytekeeper.e2e.mjs                             # the whole queue, with a fake GitHub
```

## How it works

GitHub's webhook brings the comments, and the commands write the queue. A cron run each minute does
the rest, one step at a time, by looking at what is so on GitHub now, so a run that is cut short is
picked up by the next. One run holds the queue at a time. An empty queue asks GitHub nothing, and
neither does a visit to the page: the runs keep what it shows.

## When it conflicts

GitHub's API says that a merge conflicts, not where. GAYtekeeper has no git to ask, so it reads the
files both sides changed and merges them itself, and its comment says what it found:

```text
it conflicts with main in `web/engine.js` (lines 120-134 and 300 there, by #1410), and perhaps in
`docs/old.md` (deleted or renamed there, by #1399).
```

- The lines are those of `main` when it tried. The numbers after "by" are the pull requests that
  changed the file on `main` since the two parted, from the titles of their squashes; not each has
  to be at those lines.
- "Perhaps" is a file that `main` deleted or renamed, that is no text, or that is too long to read.
- It looks at the first 100 files of the pull request and reads 4 that both sides changed. The
  comment says when there are more.
- When GitHub doesn't answer or the run is cut short, the comment is only "it conflicts with main".

The merge is a function in Rust, in the WebAssembly plugin `plugins/conflict` with its source in
`plugin-src`. `scripts/wasm-plugins.sh conflict` builds it and holds it against `git merge-tree`.

## Several repositories

Name them in `GITHUB_REPO`, separated by commas: `Bogay/ysengine, Bogay/gay-engine-examples`. A pull
request waits only for those of its own repository, and each queue tests one at a time, so two
repositories have a test running side by side. The page has a part for each.

- To add one, let CI run on its `mq/**` branches (step 1 below), give the token or the app access to
  it (step 2), change `GITHUB_REPO` (step 3), and add the webhook there with the same secret (step 4).
- The secret is good for all of them: whoever knows it can send a command in anyone's name to each
  repository in the list, so serve only repositories whose admins you trust with the others.
- They share the other settings: the base branch, the names of the required checks and the time they
  may take.
- An app's repositories belong to one account, as it has one installation id. After a repository
  was added to the installation, a token from before can still be in use for 50 minutes.
- One taken out of `GITHUB_REPO` keeps its rows, and its queue rests until it is back. The rows
  go by the name as the setting spells it, so keep its capitals as they are.

## Reviews and CODEOWNERS

It needs no `CODEOWNERS` settings of its own. Let a ruleset of the repository ask for a pull
request with "Require review from Code Owners": GitHub then refuses the merge until they approve,
and GAYtekeeper merges as the merge button does. It also asks GitHub first, and answers an `r+`
with what is missing instead of spending a CI run. GitHub doesn't always say so ahead; then the
merge is refused after the test.

Two things let a merge through without the review, as GitHub exempts whoever its token belongs to:

- the token's owner, or the app, is on the ruleset's bypass list;
- the rule is a classic branch protection, which leaves out admins unless "Do not allow bypassing
  the above settings" is on.

## Setting it up

You need a Cloudflare account and admin rights on the repositories.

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
for these repositories only, with read and write access to **Contents**, **Pull requests**, **Issues**
and **Workflows** (the last for pull requests that change a workflow). Its comments and merges then
show under your name. A public repository's checks can be read without a permission for them.

Or make a [GitHub App](https://github.com/settings/apps/new), so it comments and merges under its
own name, and a private repository's checks can be read:

- Give it those four permissions and **Checks**, read only. Turn its own webhook off (step 4 makes
  one on the repository).
- Generate a private key, which downloads a `.pem` file, and note the App ID.
- Install it on the repositories. The installation's id is the number at the end of its settings
  page's address.

### 3. Deploy it

With `gay-server` and `gay-server.wasm` from a release's `gay-server-<version>-linux-x86_64.tar.gz`
(a release after 0.8.0, which doesn't know all the names this version uses), run that `gay-server`
in place of `target/release/gay-server` and leave out the `rustup` line.

```bash
rustup target add wasm32-unknown-unknown
target/release/gay-server build apps/gaytekeeper --target workers \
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

A newer version goes up with the same `build`, into the same folder (your `wrangler.toml` there
stays as it is), and `npx wrangler deploy`. The secrets and the queue stay, and new tables or
columns are added at the first request. A version that serves one repository only can't use the
queue's table any more once this one has run, so mend a problem with a newer version, not with
`wrangler rollback`.

In this repository, the **GAYtekeeper: deploy** workflow does the update from the Actions tab, with
the Cloudflare secrets of the Website workflow. It runs `scripts/deploy-gaytekeeper.sh`, which asks
Cloudflare for the Worker's database and keeps its variables and secrets, so it needs no
`wrangler.toml` from the first deploy. Only `GITHUB_REPO` is set anew each time, to the list in the
workflow. Tick `dry_run` to check the token without uploading.

A copy you run on your own machine is a real one when it has a token and `GITHUB_REPO`: `gay-server`
reads `GH_TOKEN` from the shell, and comments and merges with it. Leave one of them out to try the
page.

### 4. Add the webhook

In each repository's settings, under Webhooks, add one: the Worker's address with `/webhook`,
content type `application/json`, the secret from step 3, and of the individual events only
**Issue comments** (which are a pull request's comments too) and **Pull requests**. Its first
delivery, a ping, should answer 200.

Try it on a small pull request first. Rulesets need no change: GAYtekeeper merges as GitHub's
merge button does, and pushes nothing to `main` itself. A check a ruleset asks for on the
pull request still holds, and a merge it refuses is taken out of the queue.

## Settings

Set them with `--var` in step 3, or in `[vars]` of the `wrangler.toml` it writes. `WEBHOOK_SECRET`,
`GH_TOKEN` and `GITHUB_APP_KEY` are the app's `secrets:` (app.yaml): it holds a handle for each, and
the server sends the token to GitHub's API alone.

| Key | Default | Meaning |
|---|---|---|
| `GITHUB_REPO` | | The repository, `owner/name`, or several, separated by commas. |
| `BASE_BRANCH` | `main` | The branch it merges into. |
| `BOT_NAME` | `gaytekeeper` | The word a command starts with. |
| `REQUIRED_CHECKS` | `check` | The checks (job names) that must be green, separated by commas. |
| `TEST_MINUTES` | `90` | How long they may take. |
| `WEBHOOK_SECRET` | | Secret: what GitHub signs the webhook with. |
| `GH_TOKEN` | | Secret: the personal access token. |
| `GITHUB_APP_ID`, `GITHUB_INSTALLATION_ID`, `GITHUB_APP_KEY` | | The app, in place of a token. The key (a secret) is the `.pem` file's text. |

## Limits

- **`r+` is the approval.** Anyone with write access can merge with it, their own pull requests
  too, unless a ruleset asks for a review.
- `r+` or `try` on a pull request from a fork runs its code in your CI as a push, with the secrets a
  push gets. Read it first, and name the commit you read (`r+ 1a2b3c4`), as a push may come in
  between.
- It tests one pull request of a repository at a time, so a queue takes as long as its CI runs added
  up.
- There is no `rollup` (several pull requests in one test) and no `r=name` or `delegate`.
- On Cloudflare's Free plan a run may make 50 requests. Three or more busy repositories can need
  more, and the rest waits for the next run.
- A run may use 10 ms of CPU there. Saying where a long file conflicts can take more: the run is cut
  short then, and the next one drops the pull request without it.
- GitHub is asked for `main` right before the merge. A push by hand in the second between the two
  is merged onto untested.
- The same goes for the branch the pull request is for. Its author can change that on GitHub without
  write access, and in that second the approved commit would be merged into the other branch: a
  ruleset on every branch that matters stops it.
