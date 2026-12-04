// Apply the theme before first paint to avoid a flash. External file (not inline) so the production
// CSP can stay `script-src 'self'` with no hashes. See docs/csp.md.
try {
  var m = localStorage.getItem('cirquora.theme') || 'system';
  var dark = m === 'dark' || (m !== 'light' && matchMedia('(prefers-color-scheme: dark)').matches);
  document.documentElement.dataset.theme = dark ? 'dark' : 'light';
} catch (e) {}
