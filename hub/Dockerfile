FROM node:22-bookworm-slim

RUN useradd -m -u 1000 -s /bin/bash pui

WORKDIR /app
COPY hub/package.json ./hub/
COPY hub/src ./hub/src

RUN mkdir -p /data && chown -R pui:pui /app /data

USER pui
ENV PUI_HUB_DATA_DIR=/data
ENV PUI_HUB_BIND_HOST=0.0.0.0
ENV PORT=4820
EXPOSE 4820

WORKDIR /app/hub
CMD ["node", "--experimental-strip-types", "src/index.ts"]
