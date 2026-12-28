/** The same as in the guide. */
export const TOKEN_COMMANDS = `pveum role add Rookery --privs "Sys.Audit Sys.PowerMgmt Sys.Syslog Datastore.Audit VM.Audit VM.PowerMgmt VM.Console VM.Snapshot VM.GuestAgent.Audit VM.Config.Options VM.Config.CPU VM.Config.Memory VM.Config.Network VM.Allocate VM.Clone VM.Config.Disk VM.Config.HWType VM.Config.Cloudinit Datastore.AllocateSpace Datastore.AllocateTemplate SDN.Use"
pveum user add rookery@pve
pveum acl modify / --users rookery@pve --roles Rookery
pveum user token add rookery@pve panel --privsep 1
pveum acl modify / --tokens 'rookery@pve!panel' --roles Rookery`;
