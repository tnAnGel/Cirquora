import type { ProxyConfig } from '@/api/types';
import { connectHost } from './pool';

export { primaryEndpoint } from './pool';

/** Ready-to-paste configuration for other software, built from one local endpoint. */
export type SnippetId = 'curl' | 'python' | 'node' | 'firefox' | 'chrome' | 'proxychains';

export const SNIPPET_IDS: SnippetId[] = ['curl', 'python', 'node', 'firefox', 'chrome', 'proxychains'];

export interface Snippet {
  id: SnippetId;
  /** Code / config text, or plain instructions for the browser settings. */
  text: string;
  /** Language of `text`: shown in a monospace block unless `prose`. */
  prose: boolean;
}

const isSocks = (c: ProxyConfig) => c.protocol === 'socks5';

/**
 * Snippets for one endpoint. Placeholders `USER:PASS` are written only when the endpoint needs credentials,
 * so the copied text never contains a stored password.
 */
export function buildSnippets(c: ProxyConfig): Record<SnippetId, Snippet> {
  const host = connectHost(c.listen_ip);
  const port = c.listen_port;
  const socks = isSocks(c);
  const cred = c.auth ? 'USER:PASS@' : '';
  // socks5h: the name is resolved by Tor, so DNS never leaves through your own connection.
  const url = `${socks ? 'socks5h' : 'http'}://${cred}${host}:${port}`;
  const bareHost = host.replace(/^\[|\]$/g, '');
  const ipCheck = 'https://check.torproject.org/api/ip';

  const curl = `curl --proxy ${url} ${ipCheck}`;
  const python = [
    'import requests  # pip install "requests[socks]"',
    '',
    `proxy = "${url}"`,
    'r = requests.get("' + ipCheck + '", proxies={"http": proxy, "https": proxy})',
    'print(r.json())',
  ].join('\n');
  const node = [
    socks ? '// npm i socks-proxy-agent' : '// npm i https-proxy-agent',
    socks ? "import { SocksProxyAgent } from 'socks-proxy-agent';" : "import { HttpsProxyAgent } from 'https-proxy-agent';",
    "import https from 'node:https';",
    '',
    `const agent = new ${socks ? 'SocksProxyAgent' : 'HttpsProxyAgent'}('${url}');`,
    `https.get('${ipCheck}', { agent }, (res) => res.pipe(process.stdout));`,
  ].join('\n');
  const kind = socks ? 'SOCKS v5' : 'HTTP';
  const firefox = [
    'Settings > General > Network Settings > Settings… > Manual proxy configuration',
    socks ? `SOCKS Host: ${bareHost}   Port: ${port}   (choose SOCKS v5)` : `HTTP Proxy: ${bareHost}   Port: ${port}   (tick "Also use this proxy for HTTPS")`,
    ...(socks ? ['Tick "Proxy DNS when using SOCKS v5".'] : []),
  ].join('\n');
  const chrome = [
    `chrome --proxy-server="${socks ? 'socks5' : 'http'}://${bareHost}:${port}"`,
    '',
    `Chrome and Edge have no proxy page of their own: they use the system proxy (${kind}, ${bareHost}, ${port}) or this launch flag.`,
  ].join('\n');
  const proxychains = [
    '# /etc/proxychains4.conf  (last lines, [ProxyList])',
    'strict_chain',
    'proxy_dns',
    '[ProxyList]',
    `${socks ? 'socks5' : 'http'} ${bareHost} ${port}${c.auth ? ' USER PASS' : ''}`,
    '',
    '# then:  proxychains4 curl ' + ipCheck,
  ].join('\n');

  return {
    curl: { id: 'curl', text: curl, prose: false },
    python: { id: 'python', text: python, prose: false },
    node: { id: 'node', text: node, prose: false },
    firefox: { id: 'firefox', text: firefox, prose: true },
    chrome: { id: 'chrome', text: chrome, prose: true },
    proxychains: { id: 'proxychains', text: proxychains, prose: false },
  };
}
