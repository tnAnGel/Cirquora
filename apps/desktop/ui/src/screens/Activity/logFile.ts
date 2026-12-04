export function logFileName(now = new Date()): string {
  const p = (n: number) => String(n).padStart(2, '0');
  return `cirquora-events-${now.getFullYear()}${p(now.getMonth() + 1)}${p(now.getDate())}-${p(now.getHours())}${p(now.getMinutes())}.log`;
}
