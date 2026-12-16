import { loadHubConfig } from './config.ts';
import { PuiHubServer } from './server.ts';

async function main() {
  const config = loadHubConfig();
  const hub = new PuiHubServer({ config });
  const addr = await hub.listen();

  console.log(`pui-hub listening on http://${addr.host}:${addr.port}`);
  console.log(`Hub name:      ${config.hub_name}`);
  console.log(`Public target: ${config.public_tls ? 'https' : 'http'}://${config.public_host}:${config.public_port}`);
  console.log(`Driver:        ${config.driver}`);
  console.log(`Daemon image:  ${config.daemon_image}`);
  console.log(`Slack bot:     ${config.slack_bot_token && config.slack_app_token ? 'Socket Mode enabled' : 'disabled (set SLACK_BOT_TOKEN & SLACK_APP_TOKEN)'}`);

  const shutdown = async () => {
    console.log('Shutting down pui-hub…');
    await hub.close();
    process.exit(0);
  };
  process.on('SIGINT', () => void shutdown());
  process.on('SIGTERM', () => void shutdown());
}

void main();
