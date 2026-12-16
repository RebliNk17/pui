import http from 'node:http';
import net from 'node:net';
import type { Duplex } from 'node:stream';
import type { SandboxManager } from './orchestrator.ts';
import type { DeveloperRecord, HubStore } from './store.ts';

export function extractBearerToken(req: http.IncomingMessage, url: URL): string | null {
  const auth = req.headers.authorization;
  if (typeof auth === 'string' && auth.startsWith('Bearer ')) {
    const tok = auth.slice(7).trim();
    if (tok) return tok;
  }
  const qTok = url.searchParams.get('token')?.trim();
  return qTok || null;
}

export function sanitizeUpstreamPath(url: URL): string {
  const clean = new URL(url.toString());
  clean.searchParams.delete('token');
  const qs = clean.searchParams.toString();
  return qs ? `${clean.pathname}?${qs}` : clean.pathname;
}

export function authenticateDeveloper(
  store: HubStore,
  req: http.IncomingMessage,
  url: URL,
): DeveloperRecord | null {
  const token = extractBearerToken(req, url);
  if (!token) return null;
  return store.getDeveloperByToken(token);
}

export async function proxyHttpToDeveloper(
  req: http.IncomingMessage,
  res: http.ServerResponse,
  url: URL,
  dev: DeveloperRecord,
  sandboxes: SandboxManager,
): Promise<void> {
  const endpoint = await sandboxes.ensureReady(dev);
  const upstreamPath = sanitizeUpstreamPath(url);

  const forwardHeaders: http.OutgoingHttpHeaders = {};
  for (const [k, v] of Object.entries(req.headers)) {
    if (v === undefined) continue;
    const lower = k.toLowerCase();
    if (lower === 'host' || lower === 'authorization' || lower === 'connection') continue;
    forwardHeaders[k] = v;
  }
  forwardHeaders.host = `${endpoint.host}:${endpoint.port}`;
  forwardHeaders.authorization = `Bearer ${endpoint.internalToken}`;
  forwardHeaders['x-pui-developer'] = dev.slug;

  await new Promise<void>((resolve) => {
    const upstreamReq = http.request(
      {
        hostname: endpoint.host,
        port: endpoint.port,
        path: upstreamPath,
        method: req.method || 'GET',
        headers: forwardHeaders,
      },
      (upstreamRes) => {
        res.writeHead(upstreamRes.statusCode || 502, upstreamRes.headers);
        upstreamRes.pipe(res);
        upstreamRes.on('end', () => resolve());
        upstreamRes.on('error', () => {
          if (!res.writableEnded) res.end();
          resolve();
        });
      },
    );

    upstreamReq.on('error', (err) => {
      if (!res.headersSent) {
        const body = JSON.stringify({
          error: `Sandbox proxy error: ${err instanceof Error ? err.message : String(err)}`,
        });
        res.writeHead(502, {
          'Content-Type': 'application/json; charset=utf-8',
          'Content-Length': String(Buffer.byteLength(body, 'utf8')),
        });
        res.end(body);
      } else if (!res.writableEnded) {
        res.end();
      }
      resolve();
    });

    req.on('aborted', () => {
      upstreamReq.destroy();
      resolve();
    });

    req.pipe(upstreamReq);
  });
}

export async function proxyWebSocketToDeveloper(
  req: http.IncomingMessage,
  clientSocket: Duplex,
  head: Buffer,
  url: URL,
  dev: DeveloperRecord,
  sandboxes: SandboxManager,
): Promise<void> {
  let endpoint;
  try {
    endpoint = await sandboxes.ensureReady(dev);
  } catch (err) {
    const msg = err instanceof Error ? err.message : String(err);
    if (!clientSocket.destroyed) {
      clientSocket.write(`HTTP/1.1 502 Bad Gateway\r\nContent-Type: text/plain\r\n\r\n${msg}`);
      clientSocket.destroy();
    }
    return;
  }

  const upstreamPath = sanitizeUpstreamPath(url);
  const upstreamSocket = net.connect(endpoint.port, endpoint.host);
  let closed = false;
  sandboxes.incProxyClient(dev.id);

  const cleanup = () => {
    if (closed) return;
    closed = true;
    sandboxes.decProxyClient(dev.id);
    if (!clientSocket.destroyed) clientSocket.destroy();
    if (!upstreamSocket.destroyed) upstreamSocket.destroy();
  };

  upstreamSocket.on('connect', () => {
    const lines: string[] = [
      `GET ${upstreamPath} HTTP/1.1`,
      `Host: ${endpoint.host}:${endpoint.port}`,
      `Authorization: Bearer ${endpoint.internalToken}`,
      `X-Pui-Developer: ${dev.slug}`,
      'Connection: Upgrade',
      'Upgrade: websocket',
    ];
    for (const key of [
      'sec-websocket-key',
      'sec-websocket-version',
      'sec-websocket-protocol',
      'sec-websocket-extensions',
      'origin',
    ]) {
      const val = req.headers[key];
      if (typeof val === 'string' && val) {
        lines.push(`${key}: ${val}`);
      }
    }
    lines.push('', '');
    upstreamSocket.write(lines.join('\r\n'));
    if (head.length > 0) {
      upstreamSocket.write(head);
    }

    upstreamSocket.pipe(clientSocket);
    clientSocket.pipe(upstreamSocket);
  });

  upstreamSocket.on('error', () => {
    if (!clientSocket.destroyed) {
      try {
        clientSocket.write('HTTP/1.1 502 Bad Gateway\r\n\r\n');
      } catch {
        // ignore
      }
    }
    cleanup();
  });
  upstreamSocket.on('close', cleanup);
  clientSocket.on('error', cleanup);
  clientSocket.on('close', cleanup);
}
