FROM node:22-bookworm-slim

RUN apt-get update && apt-get install -y --no-install-recommends \
    git ca-certificates curl ripgrep fd-find openssh-client jq gnupg \
    && ln -sf /usr/bin/fdfind /usr/local/bin/fd \
    && curl -fsSL https://cli.github.com/packages/githubcli-archive-keyring.gpg \
       -o /usr/share/keyrings/githubcli-archive-keyring.gpg \
    && chmod go+r /usr/share/keyrings/githubcli-archive-keyring.gpg \
    && echo "deb [arch=$(dpkg --print-architecture) signed-by=/usr/share/keyrings/githubcli-archive-keyring.gpg] https://cli.github.com/packages stable main" \
       > /etc/apt/sources.list.d/github-cli.list \
    && apt-get update && apt-get install -y --no-install-recommends gh \
    && rm -rf /var/lib/apt/lists/*

# Non-root developer sandbox user (UID/GID 1000 matches K8s Pod securityContext).
RUN useradd -m -u 1000 -s /bin/bash pui

WORKDIR /app
COPY daemon/package.json daemon/package-lock.json* ./daemon/
RUN cd daemon && npm install --omit=dev
COPY daemon/src ./daemon/src
COPY scripts/*.ts ./scripts/

RUN mkdir -p /home/pui/workspaces /home/pui/.pui-daemon /home/pui/.pi/agent \
    && chown -R pui:pui /app /home/pui

USER pui
ENV HOME=/home/pui
ENV PUI_DAEMON_HOME=/home/pui/.pui-daemon
ENV PI_CODING_AGENT_DIR=/home/pui/.pi/agent
ENV PUI_DAEMON_WORKSPACES=/home/pui/workspaces
ENV PUI_DAEMON_BIND=all
ENV PORT=4817
EXPOSE 4817

WORKDIR /app/daemon
CMD ["node", "--experimental-strip-types", "src/index.ts"]
