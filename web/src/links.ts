import type { Link, Network } from "./types.ts";

export type Target = { url: string } | { problem: "no_address" | "invalid" };

/** Why a link cannot be opened now, or null. */
export function whyClosed(target: Target, on: boolean) {
  if ("problem" in target && target.problem === "invalid") return "links.invalid";
  if (!on) return "links.off";
  return "url" in target ? null : "links.no_address";
}

/** The complete address of a link. What it lacks comes from the guest. The server has the same rules. */
export function addressOf(link: Link, networks: Network[]): Target {
  const { address } = link;
  if (/[\s\\\p{Cc}]/u.test(address)) return { problem: "invalid" };
  if (/^https?:\/\//i.test(address)) {
    const url = URL.canParse(address) ? new URL(address) : null;
    return url && url.username === "" && url.password === "" ? { url: address } : { problem: "invalid" };
  }
  if (!/^(:\d{1,5})?(\/(?!\/).*)?$/.test(address)) return { problem: "invalid" };
  const ips = networks.filter((network) => !network.inside).flatMap((network) => network.addresses.map(({ ip }) => ip));
  const ip = ips.find((ip) => !ip.includes(":")) ?? ips[0];
  if (ip === undefined) return { problem: "no_address" };
  return { url: `http://${ip.includes(":") ? `[${ip}]` : ip}${address}` };
}
