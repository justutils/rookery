# Updates of the guests

![The updates of a container](images/guest-updates.png)

Proxmox does not know which updates wait inside a VM or a container. A small agent in the guest tells Rookery, and installs them if you allow it. It works on Debian and Ubuntu with systemd, and needs `curl`. Guests without it say that their updates are not checked.

## Install the agent

1. Turn the guest on and open its page, then **Updates** and **Install the agent**.
2. Check the address of Rookery. An IP address also works when the DNS is down, and it is a must in the guest that provides the DNS.
3. Choose **Let Rookery install updates** if you want it. Without it, Rookery can only look.
4. Copy the command, open the console of the guest, log in as root and paste it.

The command works once, within 15 minutes, and only in that guest. The first check comes at once, then one every six hours. **Check for updates** asks for one now.

To change the address or the switch, install the agent again with a new command. The same happens when Rookery has a newer agent, which the page says: Rookery never replaces the agent by itself.

## What the agent can do

- It is a shell script, `/usr/local/sbin/rookery-agent`. You can read it before you run it.
- It calls Rookery every minute and opens no port.
- Rookery can ask it for two things only: to check, or to update one of the sources that it found. It cannot send a command, and the agent runs no text that it receives.
- The switch is in the guest. Without it the guest itself refuses an installation, whatever Rookery asks.
- It trusts only the key of your Rookery, and has a key of its own that works for that guest only. A copy of the guest is refused: install the agent again in the copy. Rookery tells a copy by its MAC addresses: when you restore a backup next to the original, ask Proxmox for new ones with **Unique**.

It also tells Rookery whether the guest provides DNS or DHCP, for the warnings before a shutdown. A choice that you make by hand in **Options** wins.

## Install the updates

**Install** asks first, and says what the update does to the network. On a guest that supports snapshots it offers one: if the snapshot fails, nothing is installed. Rookery never deletes it.

- The output appears in the page while the update runs. You can close the page.
- Packages that an update would have to remove something for are marked **by hand**. Rookery does not install them: use the console and `apt full-upgrade`.
- Your configuration files stay as they are. If a package brings a new one, its name appears at the end.
- Rookery never restarts the guest. It says when the guest asks for it.
- Services that were already running keep the old libraries until they restart. Rookery does not restart them.
- If the agent does not come within 5 minutes, the request is taken back. The same happens if Rookery restarts before the agent took it. After 30 minutes of silence during the update, Rookery stops waiting.
- While it runs, neither the guest nor its node can be shut down from Rookery. Only **Force stop** stays, for a guest that hangs.

At the end the agent checks that the packages are really installed, and that DNS and DHCP are back.

| The end | What to do |
| --- | --- |
| Done | Nothing. Delete the snapshot when you no longer need it |
| Done, with new configuration files | Compare them with yours in the guest |
| Failed | Read the output. With a snapshot, the page offers to roll back. That also takes back everything else that changed in the guest since then |
| Unknown | The guest stopped in the middle, or the agent is silent. Nothing is tried again. Open the console and run `dpkg --audit`. If it writes something, run `dpkg --configure -a` |

## Pi-hole

The agent finds Pi-hole by itself. Rookery updates it with `pihole -up`, when all its parts follow the `master` branch and it does not run in Docker. Otherwise it only shows the versions.

## Your own sources

A program that does not come from a package can have its own source: an executable file in `/etc/rookery/sources.d`, in the guest. Its name has only lower case letters, digits and `-`, 32 at most. The file and the folder must belong to root, and only root may write them, because the agent runs the file as root.

The agent calls it with one word:

| Word | What it does |
| --- | --- |
| `detect` | Ends with 0 if the program is here, and writes its title, a tab, and `yes` or `no`: whether Rookery may update it |
| `check` | Writes a line for each update, with tabs: name, old version, new version, flags. No lines means up to date. If it cannot know, it writes why to the standard error and ends with another code |
| `update` | Installs the updates. Its output appears in Rookery. Nobody can answer its questions |
| `verify` | Ends with 0 only if they are installed. The file in `$EXPECTED` holds what `check` wrote before. Otherwise it writes why to the standard error |

The flags can be empty, `security`, or `hand` for something that `update` does not install.

This one is for a program in `/opt/example-app` that publishes its version and an archive. Save it as `/etc/rookery/sources.d/example-app`:

```sh
#!/bin/sh
app=/opt/example-app
site=https://example.com/example-app

case $1 in
  detect)
    [ -f "$app/VERSION" ] || exit 1
    printf 'Example app\tyes\n'
    ;;
  check)
    new=$(curl -fsS "$site/VERSION") || exit 1
    old=$(cat "$app/VERSION")
    [ "$old" = "$new" ] || printf 'example-app\t%s\t%s\t\n' "$old" "$new"
    ;;
  update)
    archive=$(mktemp) || exit 1
    curl -fsS -o "$archive" "$site/latest.tar" && tar -xf "$archive" -C "$app" &&
      systemctl restart example-app
    rm -f "$archive"
    ;;
  verify)
    while read -r name old new; do
      now=$(cat "$app/VERSION")
      [ "$now" = "$new" ] || { echo "$name is $now and not $new" >&2; exit 1; }
    done < "$EXPECTED"
    ;;
esac
```

Then make it safe and look for updates:

```sh
chown root:root /etc/rookery/sources.d /etc/rookery/sources.d/example-app
chmod 755 /etc/rookery/sources.d /etc/rookery/sources.d/example-app
rookery-agent check
```

## Remove the agent

**Remove the agent** in the page makes Rookery forget it. To take it out of the guest too:

```sh
rookery-agent remove
```

It leaves your own sources where they are.

## When it does not work

Look at the log in the guest:

```sh
journalctl -u rookery-agent
```

| What it says | Cause |
| --- | --- |
| The certificate is not the one of your Rookery | Rookery has a new key, or something between the two answers in its place, such as a reverse proxy. Give the address of Rookery itself, and install the agent again |
| Rookery does not answer | The address changed, or the guest cannot reach the port of Rookery, 8443 unless you changed it. Install the agent again with the right address |
| Rookery does not know this guest any more | The agent was removed in Rookery, or the node was removed and added again |
| This is not the guest that the command was made for, or it is a copy of it | The guest was cloned, or its network card changed. Install the agent again |

A certificate renewed with the same key goes on working.
