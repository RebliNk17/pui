export interface SlackSocketEnvelope {
  envelope_id?: string;
  type: string;
  payload?: Record<string, unknown>;
  accepts_response_payload?: boolean;
  reason?: string;
}

export interface SlackSocketHandlers {
  onEvent: (payload: Record<string, unknown>) => Promise<void>;
  onSlashCommand: (payload: Record<string, unknown>) => Promise<Record<string, unknown> | void>;
  onInteractive: (payload: Record<string, unknown>) => Promise<Record<string, unknown> | void>;
  onLog?: (msg: string) => void;
}

/**
 * Lightweight, dependency-free Slack Socket Mode client using Node's native `fetch` & `WebSocket`.
 * Maintains an outbound WebSocket connection to Slack (zero public inbound webhooks needed)
 * with automatic reconnection and immediate envelope ACKs.
 */
export class SlackSocketModeClient {
  private readonly appToken: string;
  private readonly apiBase: string;
  private readonly handlers: SlackSocketHandlers;
  private ws: WebSocket | null = null;
  private stopped = false;
  private reconnectDelayMs = 1000;
  private reconnectTimer: ReturnType<typeof setTimeout> | null = null;

  constructor(
    appToken: string,
    handlers: SlackSocketHandlers,
    apiBase = 'https://slack.com/api',
  ) {
    this.appToken = appToken;
    this.handlers = handlers;
    this.apiBase = apiBase.replace(/\/+$/, '');
  }

  async start(): Promise<void> {
    this.stopped = false;
    await this.connect();
  }

  stop(): void {
    this.stopped = true;
    if (this.reconnectTimer) {
      clearTimeout(this.reconnectTimer);
      this.reconnectTimer = null;
    }
    if (this.ws) {
      try {
        this.ws.close();
      } catch {
        // ignore
      }
      this.ws = null;
    }
  }

  private log(msg: string): void {
    this.handlers.onLog?.(msg);
  }

  private async openConnectionUrl(): Promise<string> {
    const res = await fetch(`${this.apiBase}/apps.connections.open`, {
      method: 'POST',
      headers: {
        Authorization: `Bearer ${this.appToken}`,
        'Content-Type': 'application/x-www-form-urlencoded',
      },
      signal: AbortSignal.timeout(15_000),
    });
    const data = (await res.json()) as { ok?: boolean; url?: string; error?: string };
    if (!res.ok || !data.ok || !data.url) {
      throw new Error(`apps.connections.open failed: ${data.error || `HTTP ${res.status}`}`);
    }
    return data.url;
  }

  private scheduleReconnect(): void {
    if (this.stopped || this.reconnectTimer) return;
    const delay = this.reconnectDelayMs;
    this.reconnectDelayMs = Math.min(30_000, Math.floor(this.reconnectDelayMs * 1.8));
    this.log(`Slack Socket Mode reconnecting in ${delay}ms…`);
    this.reconnectTimer = setTimeout(() => {
      this.reconnectTimer = null;
      void this.connect().catch((err) => {
        this.log(`Slack Socket Mode reconnect error: ${err instanceof Error ? err.message : String(err)}`);
        this.scheduleReconnect();
      });
    }, delay);
    this.reconnectTimer.unref();
  }

  private async connect(): Promise<void> {
    if (this.stopped) return;
    const wsUrl = await this.openConnectionUrl();
    if (this.stopped) return;

    const ws = new WebSocket(wsUrl);
    this.ws = ws;

    ws.addEventListener('open', () => {
      this.reconnectDelayMs = 1000;
      this.log('Slack Socket Mode connected.');
    });

    ws.addEventListener('message', (ev) => {
      let envelope: SlackSocketEnvelope;
      try {
        envelope = JSON.parse(String(ev.data)) as SlackSocketEnvelope;
      } catch {
        return;
      }
      void this.handleEnvelope(ws, envelope);
    });

    ws.addEventListener('close', () => {
      if (this.ws === ws) this.ws = null;
      if (!this.stopped) this.scheduleReconnect();
    });

    ws.addEventListener('error', () => {
      // close event follows and triggers reconnect
    });
  }

  private ack(ws: WebSocket, envelopeId: string | undefined, payload?: Record<string, unknown>): void {
    if (!envelopeId || ws.readyState !== WebSocket.OPEN) return;
    ws.send(JSON.stringify(payload ? { envelope_id: envelopeId, payload } : { envelope_id: envelopeId }));
  }

  private async handleEnvelope(ws: WebSocket, envelope: SlackSocketEnvelope): Promise<void> {
    if (envelope.type === 'hello') {
      return;
    }

    if (envelope.type === 'disconnect') {
      this.log(`Slack requested disconnect (${envelope.reason || 'unknown'}); cycling socket.`);
      try {
        ws.close();
      } catch {
        // ignore
      }
      return;
    }

    const payload = envelope.payload || {};

    if (envelope.type === 'slash_commands') {
      try {
        const reply = await this.handlers.onSlashCommand(payload);
        this.ack(ws, envelope.envelope_id, reply || undefined);
      } catch (err) {
        this.ack(ws, envelope.envelope_id, {
          response_type: 'ephemeral',
          text: `Command failed: ${err instanceof Error ? err.message : String(err)}`,
        });
      }
      return;
    }

    if (envelope.type === 'interactive') {
      this.ack(ws, envelope.envelope_id);
      try {
        await this.handlers.onInteractive(payload);
      } catch (err) {
        this.log(`Slack interactive handler error: ${err instanceof Error ? err.message : String(err)}`);
      }
      return;
    }

    if (envelope.type === 'events_api') {
      // Slack requires ACK within 3 seconds; dispatch asynchronously.
      this.ack(ws, envelope.envelope_id);
      try {
        await this.handlers.onEvent(payload);
      } catch (err) {
        this.log(`Slack event handler error: ${err instanceof Error ? err.message : String(err)}`);
      }
      return;
    }

    this.ack(ws, envelope.envelope_id);
  }
}
