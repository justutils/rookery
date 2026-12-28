const FILE = "rookery-authority.crt";

/** What to paste in the console of a container. `null` for a system whose way is not known. */
export function trustCommand(system: string | null, pem: string): string | null {
  const [folder, update] = way(system) ?? [];
  if (!folder) return null;
  return `cat > ${folder}/${FILE} << 'END'\n${pem.trim()}\nEND\n${update}\n`;
}

function way(system: string | null): [string, string] | null {
  switch (system) {
    case "debian":
    case "ubuntu":
    case "devuan":
    case "alpine":
      return ["/usr/local/share/ca-certificates", "update-ca-certificates"];
    case "fedora":
    case "centos":
      return ["/etc/pki/ca-trust/source/anchors", "update-ca-trust"];
    default:
      return null;
  }
}
