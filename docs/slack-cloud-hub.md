# Pui Cloud Hub & Slack Bot (Kubernetes)

`hub/` is a central Kubernetes control plane (`pui-hub`) that lets developers talk to **Pui Cloud** directly in Slack while launching **isolated per-developer cloud agent sandboxes** (`pui-daemon` Pods + PVCs) using each developer's own GitHub identity, AI provider keys, skills, MCP servers, and repos.

---

## Architecture

1. **Slack Socket Mode Bridge (`hub/src/slack-bridge.ts`, `hub/src/slack-socket.ts`)**
   - Connects outbound to Slack via Socket Mode (`SLACK_APP_TOKEN` + `SLACK_BOT_TOKEN`) — no public Slack webhook endpoint required.
   - Maps `(team_id, channel_id, thread_ts)` to a cloud `LiveAgent` session inside the triggering developer's personal sandbox.
   - Posts live grouped tool progress updates (*`read 4 files · ran 2 commands`*), converts Markdown replies to Slack `mrkdwn` (with fence-safe chunk splitting), and renders **Block Kit buttons** for tool approvals and `pui_ask_questions`.
2. **Per-Developer Sandbox Orchestrator (`hub/src/orchestrator.ts`, `hub/src/drivers/`)**
   - **`k8s` driver (production):** Creates one isolated `PersistentVolumeClaim`, `Secret`, `Service`, and hardened non-root `Pod` (`pui-dev-<slug>`) per developer. Automatically scales idle pods to zero after `PUI_HUB_IDLE_TIMEOUT_SEC` (default 30m) while preserving the developer's PVC, and wakes on demand in ~3–5 seconds.
   - **`docker` driver (single-VM / local Mac testing):** Runs one isolated Docker container + named volume per developer.
   - **`process` driver (dev / automated tests):** Spawns local isolated `pui-daemon` child processes.
3. **Pui Remote v1 Auth Reverse Proxy (`hub/src/proxy.ts`)**
   - Exposes Pui's existing Remote v1 HTTP (`/v1/*`) and WebSocket (`/v1/ws`, `/v1/rpc`) APIs at one HTTPS URL.
   - Authenticates each developer's personal bearer token and transparently routes traffic to their pod.
   - **Result:** Pui Desktop's existing **Settings → Cloud Host → Sync to Cloud** populates each developer's K8s PVC automatically, and every session started in Slack shows up live in that developer's Pui Desktop & Mobile sidebars.

---

## Multi-Developer Security Model

- **OS-level container isolation:** Each developer's credentials (`~/.pi/agent/auth.json`, `~/.ssh`, `~/.config/gh`, skills, MCPs) live exclusively inside their own K8s PVC and Pod — never in a shared database or shared OS user.
- **Network isolation:** `k8s/network-policy.yaml` restricts sandbox Pod ingress to `pui-hub:4817` only and blocks cloud IMDS (`169.254.169.254/32`).
- **Thread ownership enforcement:** Because a running pod holds the triggering developer's credentials, only the Slack user who started a thread can steer its agent or click **Approve / Deny / Question** buttons in that thread.

---

## Step 1: Create the Slack App

1. Go to [api.slack.com/apps](https://api.slack.com/apps) → **Create New App** → **From a manifest**.
2. Paste `k8s/slack-app-manifest.yaml`.
3. Under **Basic Information → App-Level Tokens**, generate a token with scope `connections:write` → copy **`SLACK_APP_TOKEN`** (`xapp-...`).
4. Under **Install App**, install to your workspace → copy **`SLACK_BOT_TOKEN`** (`xoxb-...`).

---

## Step 2: Build & Push Images

```sh
# From repository root
docker build -f daemon/Dockerfile -t ghcr.io/your-org/pui-daemon:latest .
docker build -f hub/Dockerfile -t ghcr.io/your-org/pui-hub:latest .
docker push ghcr.io/your-org/pui-daemon:latest
docker push ghcr.io/your-org/pui-hub:latest
```

---

## Step 3: Deploy to Kubernetes

1. Edit `k8s/hub-deployment.yaml` with your image registry paths and `PUI_HUB_PUBLIC_HOST` (e.g. `pui.internal.company.com`).
2. Apply manifests and create the Slack secret:

```sh
kubectl apply -f k8s/namespace.yaml
kubectl apply -f k8s/rbac.yaml
kubectl apply -f k8s/network-policy.yaml

kubectl -n pui-cloud create secret generic pui-hub-slack \
  --from-literal=SLACK_BOT_TOKEN="xoxb-..." \
  --from-literal=SLACK_APP_TOKEN="xapp-..." \
  --dry-run=client -o yaml | kubectl apply -f -

kubectl apply -f k8s/hub-deployment.yaml
```

---

## Step 4: Developer Onboarding (30 seconds per dev)

1. In Slack, run **`/pui connect`** (or DM `@Pui` for the first time).
2. Copy the private `pui://pair?...` link from the ephemeral reply.
3. Open **Pui Desktop → Settings → Cloud Host**, paste the link, click **Connect**, and click **Sync to Cloud** (AI providers, GitHub SSH/`gh` auth, skills, MCPs, and repos).
4. Start chatting in Slack:
   - DM `@Pui` directly, or `@Pui fix the flaky test` in a channel.
   - Bind a channel's default repo with `/pui repo org/repo` (or pass `repo:org/repo` inline).
   - Set a channel's permission mode with `/pui mode plan` or `/pui mode manual` (or pass `mode:manual` inline).
   - Open Pui Desktop or Pui Mobile anytime to inspect live diffs, browse files, or approve dialogs in sync with Slack.

---

## Local Testing (without Kubernetes)

```sh
# Using local isolated processes (fastest, no Docker needed):
PUI_HUB_DRIVER=process \
PUI_HUB_PUBLIC_HOST=127.0.0.1 \
PUI_HUB_PUBLIC_TLS=0 \
SLACK_BOT_TOKEN=xoxb-... \
SLACK_APP_TOKEN=xapp-... \
npm --prefix hub start

# Or using local Docker containers:
docker build -f daemon/Dockerfile -t pui-daemon:latest .
PUI_HUB_DRIVER=docker \
PUI_DAEMON_IMAGE=pui-daemon:latest \
SLACK_BOT_TOKEN=xoxb-... \
SLACK_APP_TOKEN=xapp-... \
npm --prefix hub start
```
