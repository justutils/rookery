/** What the server gives to install the agent in a guest. */
export interface Invitation {
  code: string;
  /** What `curl` compares with the key of the server. */
  pin: string;
  /** Null when the guests cannot reach Rookery where it listens. */
  address: string | null;
  port: number;
}

/** A name or an address as it stands in a link. Null for anything else: it becomes part of a command. */
export function hostText(text: string): string | null {
  const host = text.trim();
  if (/^[0-9a-f:.]+$/i.test(host) && host.split(":").length > 2) return `[${host}]`;
  return /^[a-z0-9][a-z0-9.-]*$/i.test(host) ? host : null;
}

/** What to paste in the console of a guest. Null without a good address. */
export function agentCommand({ code, pin, port }: Omit<Invitation, "address">, address: string, updates: boolean): string | null {
  const host = hostText(address);
  if (host === null) return null;
  const place = `${host}:${port}`;
  return [
    "command -v curl >/dev/null || { apt-get update && apt-get install -y curl; }",
    `f=$(mktemp) && curl -q -fsSk --noproxy '*' --pinnedpubkey sha256//${pin} -o "$f" 'https://${place}/agent/install' && sh "$f" install '${place}' ${pin} ${code} ${updates ? "yes" : "no"}`,
    'rm -f "$f"',
  ].join("; ");
}
