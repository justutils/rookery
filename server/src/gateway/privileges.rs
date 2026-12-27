//! Every privilege of Proxmox VE.

use serde::{Deserialize, Serialize};

macro_rules! privileges {
    ($($variant:ident, $name:literal, $state:ident;)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        pub enum Privilege {
            $(#[serde(rename = $name)] $variant,)*
        }

        impl Privilege {
            pub const ALL: [Privilege; [$($name),*].len()] = [$(Privilege::$variant),*];

            pub fn name(self) -> &'static str {
                match self {
                    $(Privilege::$variant => $name,)*
                }
            }

            /// Whether a served call uses it. The others cannot be given: a token
            /// made today must not gain power when an update serves more calls.
            pub fn is_open(self) -> bool {
                match self {
                    $(Privilege::$variant => privileges!(@$state),)*
                }
            }
        }
    };
    (@open) => { true };
    (@closed) => { false };
}

privileges! {
    DatastoreAllocate, "Datastore.Allocate", closed;
    DatastoreAllocateSpace, "Datastore.AllocateSpace", closed;
    DatastoreAllocateTemplate, "Datastore.AllocateTemplate", closed;
    DatastoreAudit, "Datastore.Audit", open;
    GroupAllocate, "Group.Allocate", closed;
    MappingAudit, "Mapping.Audit", closed;
    MappingModify, "Mapping.Modify", closed;
    MappingUse, "Mapping.Use", closed;
    PermissionsModify, "Permissions.Modify", closed;
    PoolAllocate, "Pool.Allocate", closed;
    PoolAudit, "Pool.Audit", closed;
    RealmAllocate, "Realm.Allocate", closed;
    RealmAllocateUser, "Realm.AllocateUser", closed;
    SdnAllocate, "SDN.Allocate", closed;
    SdnAudit, "SDN.Audit", closed;
    SdnUse, "SDN.Use", closed;
    SysAccessNetwork, "Sys.AccessNetwork", closed;
    SysAudit, "Sys.Audit", open;
    SysConsole, "Sys.Console", closed;
    SysIncoming, "Sys.Incoming", closed;
    SysModify, "Sys.Modify", closed;
    SysPowerMgmt, "Sys.PowerMgmt", open;
    SysSyslog, "Sys.Syslog", open;
    UserModify, "User.Modify", closed;
    VmAllocate, "VM.Allocate", closed;
    VmAudit, "VM.Audit", open;
    VmBackup, "VM.Backup", closed;
    VmClone, "VM.Clone", closed;
    VmConfigCdrom, "VM.Config.CDROM", closed;
    VmConfigCpu, "VM.Config.CPU", open;
    VmConfigCloudinit, "VM.Config.Cloudinit", closed;
    VmConfigDisk, "VM.Config.Disk", closed;
    VmConfigHWType, "VM.Config.HWType", closed;
    VmConfigMemory, "VM.Config.Memory", open;
    VmConfigNetwork, "VM.Config.Network", open;
    VmConfigOptions, "VM.Config.Options", open;
    VmConsole, "VM.Console", closed;
    VmGuestAgentAudit, "VM.GuestAgent.Audit", open;
    VmGuestAgentFileRead, "VM.GuestAgent.FileRead", closed;
    VmGuestAgentFileSystemMgmt, "VM.GuestAgent.FileSystemMgmt", closed;
    VmGuestAgentFileWrite, "VM.GuestAgent.FileWrite", closed;
    VmGuestAgentUnrestricted, "VM.GuestAgent.Unrestricted", closed;
    VmMigrate, "VM.Migrate", closed;
    VmPowerMgmt, "VM.PowerMgmt", open;
    VmReplicate, "VM.Replicate", closed;
    VmSnapshot, "VM.Snapshot", open;
    VmSnapshotRollback, "VM.Snapshot.Rollback", open;
}

impl Privilege {
    pub fn from_name(name: &str) -> Option<Privilege> {
        Privilege::ALL.into_iter().find(|one| one.name() == name)
    }
}
