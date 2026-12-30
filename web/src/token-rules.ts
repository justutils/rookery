import type { ApiGrant, ApiPrivilege, NodeView, PveNode } from "./types.ts";

/** Guests with a longer ID have none in the API. */
const LARGEST_ID = 999_999;

/** What a new token can do: read. */
export const FIRST_PRIVILEGES = ["VM.Audit", "Sys.Audit", "Datastore.Audit"];

/** The ID that the API gives to a guest. */
export function apiId(node: PveNode, vmid: number): number | null {
  return vmid <= LARGEST_ID ? node.api_prefix * 1_000_000 + vmid : null;
}

export const nameInApi = (node: PveNode) => node.api_name ?? node.pve_node;

/** The nodes that the API leaves out, because an older one has the same name there. */
export function leftOut(nodes: PveNode[]): PveNode[] {
  const taken = new Set<string>();
  return [...nodes]
    .sort((a, b) => a.id - b.id)
    .filter((node) => {
      const name = nameInApi(node).toLowerCase();
      if (taken.has(name)) return true;
      taken.add(name);
      return false;
    });
}

/** The names that PDM accepts for a remote. */
const REMOTE = /^[A-Za-z0-9_][A-Za-z0-9._-]{1,31}$/;

/** The nodes that only the format of PDM leaves out, because of their name. */
export function notInPdm(nodes: PveNode[]): PveNode[] {
  const gone = leftOut(nodes);
  return nodes.filter((node) => !gone.includes(node) && !REMOTE.test(nameInApi(node)));
}

/** The value of a place in the list: "", "3" or "3/102". */
export const placeOf = ({ node_id, vmid }: Pick<ApiGrant, "node_id" | "vmid">) =>
  node_id === null ? "" : vmid === null ? String(node_id) : `${node_id}/${vmid}`;

export function readPlace(value: string): Pick<ApiGrant, "node_id" | "vmid"> {
  const [node, vmid] = value.split("/");
  return { node_id: node ? Number(node) : null, vmid: vmid ? Number(vmid) : null };
}

/** Whether a privilege means something for one guest alone. */
export const fitsGuest = (name: string) => name.startsWith("VM.");

/** The privileges in the groups of Proxmox, the first word of their names. */
export function grouped(privileges: ApiPrivilege[]): [string, ApiPrivilege[]][] {
  const groups = new Map<string, ApiPrivilege[]>();
  for (const privilege of privileges) {
    const group = privilege.name.split(".")[0]!;
    groups.set(group, [...(groups.get(group) ?? []), privilege]);
  }
  return [...groups];
}

/** What the tokens of the nodes lack, of what these permissions give. */
export function lacking(grants: Pick<ApiGrant, "node_id" | "privileges">[], nodes: NodeView[]): [NodeView, string[]][] {
  const found = nodes.map((view): [NodeView, string[]] => {
    const here = grants.filter(({ node_id }) => node_id === null || node_id === view.node.id);
    // The one for snapshots includes the one for going back to them.
    const wanted = here.flatMap(({ privileges }) => privileges.map((name) => (name === "VM.Snapshot.Rollback" ? "VM.Snapshot" : name)));
    const names = view.missing_privileges.map(({ privilege }) => privilege).filter((name) => wanted.includes(name));
    return [view, [...new Set(names)]];
  });
  return found.filter(([, names]) => names.length > 0);
}
