#!/usr/bin/perl
# Saves sample answers of the Proxmox API for Rookery's tests, without private data.
#
# Run it as root on a Proxmox VE node. It only reads. It writes to ./fixtures.
# Usage: perl record-fixtures.pl [user or token whose permissions are read]
#
# Only fields known to be harmless keep their text. Any other text becomes "redacted".

use strict;
use warnings;

use JSON;

my $userid = shift @ARGV;
die "Usage: $0 [user or token]\n" if @ARGV;

my $out = 'fixtures';
die "The folder '$out' already exists. Remove it or run this elsewhere.\n" if -e $out;

# Text fields copied as they are.
my %keep = map { $_ => 1 } qw(
    type status level mode version release pveversion kversion sysname machine lock hastate
);
# Text fields that Proxmox sometimes uses for numbers.
my %numeric = map { $_ => 1 } qw(vmid loadavg mhz wait idle);

my %nodes;

sub fake_node {
    my ($name) = @_;
    my $index = keys %nodes;
    $nodes{$name} = 'node-' . chr(ord('a') + $index) if !defined $nodes{$name};
    return $nodes{$name};
}

sub fetch {
    my ($path, @args) = @_;
    open(my $pipe, '-|', 'pvesh', 'get', $path, @args, '--output-format', 'json')
        or die "Cannot run pvesh: $!\n";
    local $/;
    my $text = <$pipe>;
    close($pipe) or die "pvesh get $path failed\n";
    return JSON->new->utf8->allow_nonref->decode($text);
}

sub clean_text {
    my ($key, $value, $object) = @_;
    return $value if $keep{$key};
    return $value if $numeric{$key} && $value =~ /^[0-9.]+$/;
    return '192.0.2.10' if $key eq 'ip';
    return fake_node($value) if $key eq 'node';
    if ($key eq 'name') {
        return "guest-$object->{vmid}" if defined $object->{vmid};
        return fake_node($value) if ($object->{type} // '') eq 'node';
    }
    return 'node/' . fake_node($1) if $key eq 'id' && $value =~ m{^node/(.+)$};
    return 'redacted';
}

sub clean {
    my ($key, $value, $object) = @_;
    if (ref $value eq 'HASH') {
        return { map { $_ => clean($_, $value->{$_}, $value) } sort keys %$value };
    }
    return [map { clean($key, $_, $object) } @$value] if ref $value eq 'ARRAY';
    return $value if !defined $value || ref $value; # null, true, false
    # A JSON number has no string flag, so encoding it again gives no quotes.
    return $value if JSON->new->allow_nonref->encode($value) !~ /^"/;
    return clean_text($key, $value, $object);
}

# Paths name nodes, storages and pools, so only the known kinds are kept.
sub clean_permissions {
    my ($permissions) = @_;
    my %clean;
    for my $path (keys %$permissions) {
        my $new = $path;
        if ($path =~ m{^/nodes/([^/]+)$}) {
            $new = '/nodes/' . fake_node($1);
        } elsif ($path !~ m{^/(?:access|access/groups|nodes|pool|sdn|storage|mapping|vms(?:/\d+)?)?$}) {
            next;
        }
        $clean{$new} = $permissions->{$path};
    }
    return \%clean;
}

my %storages = map { $_ => $_ } qw(local local-lvm local-zfs);
my $storage_count = 0;

# The names of the files can tell what someone runs.
sub clean_volumes {
    my ($volumes, $kind, $ending) = @_;
    my $count = 0;
    return [map { +{
        volid => "local:$kind-" . ++$count . $ending,
        content => $_->{content}, format => $_->{format}, size => $_->{size}, ctime => $_->{ctime},
    } } @$volumes];
}

sub clean_bridges {
    my ($bridges) = @_;
    my ($count, @clean) = (0);
    for my $bridge (@$bridges) {
        my %new = (iface => 'vmbr' . $count++);
        exists $bridge->{$_} and $new{$_} = $bridge->{$_} for qw(type active autostart bridge_vlan_aware);
        $new{comments} = "redacted\n" if defined $bridge->{comments};
        push @clean, \%new;
    }
    return \@clean;
}

# The list is the same for everyone. Two entries are enough.
sub clean_official {
    my ($templates) = @_;
    my @sorted = sort { $a->{template} cmp $b->{template} } @$templates;
    my @kept = qw(template package os section type version headline architecture);
    return [map { my $one = $_; +{ map { $_ => $one->{$_} } grep { defined $one->{$_} } @kept } }
        grep { defined } @sorted[0, 1]];
}

sub clean_storages {
    my ($storages) = @_;
    my $clean = clean('', $storages);
    for my $i (0 .. $#$storages) {
        my $name = $storages->[$i]->{storage};
        $storages{$name} //= 'storage-' . ++$storage_count;
        $clean->[$i]->{storage} = $storages{$name};
        $clean->[$i]->{content} = $storages->[$i]->{content};
    }
    return $clean;
}

# The error text of a task can name anything, so only the known outcomes are kept.
sub clean_tasks {
    my ($tasks) = @_;
    my $clean = clean('', $tasks);
    for my $i (0 .. $#$tasks) {
        my ($task, $new) = ($tasks->[$i], $clean->[$i]);
        my $id = $task->{id} // '';
        $new->{id} = $id =~ /^\d+$/ ? "$id" : '';
        $new->{user} = 'user@pve';
        my $status = $task->{status};
        $new->{status} = 'redacted' if defined $status && $status !~ /^(?:OK|RUNNING|WARNINGS: \d+)$/;
        $new->{upid} = sprintf('UPID:%s:%08X:%08X:%08X:%s:%s:user@pve:',
            $new->{node}, @$task{qw(pid pstart starttime)}, $task->{type}, $new->{id});
    }
    return $clean;
}

sub clean_journal {
    my ($lines) = @_;
    my @clean = @$lines;
    $_ = 'cursor' for grep { defined } @clean[0, -1];
    for my $line (@clean) {
        next if $line eq 'cursor' || $line eq '-- Reboot --';
        my ($date) = $line =~ /^(\w{3} [\d ]\d \d\d:\d\d:\d\d) /;
        $line = ($date // 'Jan 01 00:00:00') . ' node-a service[1]: message';
    }
    return \@clean;
}

sub clean_records {
    my ($records) = @_;
    my %text = (c => 'cursor', h => 'node-a', id => 'service', msg => 'message');
    my @clean;
    for my $record (@$records) {
        my %new;
        for my $key (keys %$record) {
            if (exists $text{$key}) {
                $new{$key} = $text{$key};
            } elsif ($key =~ /^(?:t|p|pid)$/) {
                $new{$key} = $record->{$key} + 0;
            } elsif ($key eq 'ty') {
                $new{$key} = $record->{$key};
            } else {
                $new{$key} = 'redacted';
            }
        }
        push @clean, \%new;
    }
    return \@clean;
}

sub clean_packages {
    my ($packages) = @_;
    my @kept = qw(Package Version OldVersion Origin CurrentState RunningKernel);
    return [
        map { my $package = $_; +{ map { $_ => $package->{$_} } grep { defined $package->{$_} } @kept } }
            @$packages
    ];
}

my (%macs, %addresses);

sub fake_mac {
    my ($mac) = @_;
    return $mac if $mac eq '00:00:00:00:00:00';
    my $next = sprintf('02:00:00:00:00:%02X', 1 + keys %macs);
    return $macs{ uc $mac } //= $next;
}

sub fake_address {
    my ($address) = @_;
    return $address if $address =~ /^127\./ || $address eq '::1';
    return 'fe80::1' if $address =~ /^fe[89ab]/i;
    my $next = 21 + keys %addresses;
    return $addresses{$address} //= $address =~ /:/ ? "2001:db8::$next" : "192.0.2.$next";
}

# Network cards: "name=eth0,bridge=vmbr0,hwaddr=02:...". Unknown parts are left out.
sub clean_card {
    my ($text) = @_;
    my @clean;
    for my $part (split /,/, $text) {
        my ($key, $value) = split /=/, $part, 2;
        next if !defined $value;
        if ($value =~ /^[0-9A-Fa-f]{2}(?::[0-9A-Fa-f]{2}){5}$/) {
            $value = fake_mac($value);
            $key = 'virtio' if $key !~ /^(?:hwaddr|virtio|e1000|e1000e|vmxnet3|rtl8139)$/;
        } elsif ($key =~ /^(?:ip6?|gw6?)$/) {
            my ($address, $size) = $value =~ m{^([0-9A-Fa-f.:]*[.:][0-9A-Fa-f.:]*)(/\d+)?$};
            if (defined $address) {
                $value = fake_address($address) . ($size // '');
            } elsif ($value !~ /^(?:dhcp|manual|auto)$/) {
                next;
            }
        } elsif ($key eq 'bridge') {
            $value = 'vmbr0';
        } elsif ($key eq 'name') {
            $value = 'eth0' if $value !~ /^eth\d+$/;
        } elsif ($key eq 'type') {
            $value = 'veth';
        } else {
            next;
        }
        push @clean, "$key=$value";
    }
    return join(',', @clean);
}

my %harmless = map { $_ => 1 } qw(
    arch ostype cores memory swap onboot unprivileged sockets vcpus cpulimit cpuunits balloon template
    protection
);

sub clean_option {
    my ($key, $value) = @_;
    return clean($key, $value) if ref $value || !defined $value;
    # Some versions of Perl write a number as text once an expression has read it, so they read a copy.
    my $text = $value;
    return clean_card($text) if $key =~ /^(?:net|ipconfig)\d+$/;
    return $value if $harmless{$key} && $text =~ /^[\w.-]+$/;
    return $value if $key eq 'vga' && $text =~ /^(?:serial\d|std|qxl|virtio|none)$/;
    return $value if $key eq 'agent' && $text =~ /^(?:enabled=)?[01]$/;
    return 'redacted';
}

sub clean_config {
    my ($config) = @_;
    return { map { $_ => clean_option($_, $config->{$_}) } sort keys %$config };
}

sub clean_pending {
    my ($entries) = @_;
    my @clean;
    for my $entry (@$entries) {
        my %new = (key => $entry->{key});
        $new{$_} = clean_option($entry->{key}, $entry->{$_}) for grep { exists $entry->{$_} } qw(value pending);
        $new{delete} = $entry->{delete} if exists $entry->{delete};
        push @clean, \%new;
    }
    return \@clean;
}

sub clean_interfaces {
    my ($interfaces) = @_;
    my ($count, @clean) = (0);
    for my $interface (@$interfaces) {
        my %new = (name => $interface->{name});
        $count++;
        $new{name} = "card-$count" if $new{name} !~ /^(?:lo|eth\d+|docker\d+)$/;
        my $mac = $interface->{'hardware-address'};
        $new{'hardware-address'} = fake_mac($mac) if defined $mac;
        my @addresses;
        for my $address (@{ $interface->{'ip-addresses'} // [] }) {
            push @addresses, {
                'ip-address' => fake_address($address->{'ip-address'}),
                'ip-address-type' => $address->{'ip-address-type'} =~ /6/ ? 'inet6' : 'inet',
                'prefix' => $address->{prefix},
            };
        }
        $new{'ip-addresses'} = \@addresses if $interface->{'ip-addresses'};
        push @clean, \%new;
    }
    return \@clean;
}

sub clean_snapshots {
    my ($snapshots) = @_;
    my %names = (current => 'current');
    my $count = 0;
    $names{ $_->{name} } //= 'snapshot-' . ++$count for @$snapshots;
    my $clean = clean('', $snapshots);
    for my $i (0 .. $#$snapshots) {
        my ($snapshot, $new) = ($snapshots->[$i], $clean->[$i]);
        $new->{name} = $names{ $snapshot->{name} };
        $new->{parent} = $names{ $snapshot->{parent} } // 'redacted' if defined $snapshot->{parent};
    }
    return $clean;
}

sub clean_task_log {
    my ($lines) = @_;
    return [map { { n => $_->{n}, t => $_->{t} eq 'TASK OK' ? 'TASK OK' : "line $_->{n}" } } @$lines];
}

my $cluster = fetch('/cluster/status');
my ($local) = map { $_->{name} } grep { $_->{type} eq 'node' && $_->{local} } @$cluster;
die "Cannot find the name of this node.\n" if !defined $local;
fake_node($local);

my %files = (
    'version' => clean('', fetch('/version')),
    'cluster-status' => clean('', $cluster),
    'nodes' => clean('', fetch('/nodes')),
    'node-status' => clean('', fetch("/nodes/$local/status")),
    'qemu' => clean('', fetch("/nodes/$local/qemu")),
    'lxc' => clean('', fetch("/nodes/$local/lxc")),
    'permissions' => clean_permissions(
        fetch('/access/permissions', $userid ? ('--userid', $userid) : ()),
    ),
    'storage' => clean_storages(fetch("/nodes/$local/storage")),
    'rrddata-hour' => clean('', fetch("/nodes/$local/rrddata", '--timeframe', 'hour')),
    'tasks' => clean_tasks(fetch("/nodes/$local/tasks", '--source', 'all', '--limit', '20')),
    'journal' => clean_journal(fetch("/nodes/$local/journal", '--lastentries', '20')),
    'apt-update' => clean_packages(fetch("/nodes/$local/apt/update")),
    'apt-versions' => clean_packages(fetch("/nodes/$local/apt/versions")),
);
# Some answers exist only on some nodes, so a failure leaves out one file.
sub optional {
    my ($name, $reason, $read) = @_;
    my $data = eval { $read->() };
    if (defined $data) {
        $files{$name} = $data;
    } else {
        print "Left out $name: $reason.\n";
    }
}

for my $kind (['vztmpl', 'vztmpl/template', '.tar.zst'], ['iso', 'iso/image', '.iso']) {
    my ($content, @names) = @$kind;
    my ($storage) = grep { $_->{active} && ($_->{content} // '') =~ /\b$content\b/ }
        @{ fetch("/nodes/$local/storage") };
    if (!$storage) {
        print "Left out storage-content-$content: no storage has them.\n";
        next;
    }
    optional("storage-content-$content", 'it cannot be read', sub {
        clean_volumes(fetch("/nodes/$local/storage/$storage->{storage}/content", '--content', $content), @names);
    });
}
optional('network-bridges', 'it cannot be read',
    sub { clean_bridges(fetch("/nodes/$local/network", '--type', 'any_bridge')) });
optional('aplinfo', 'it cannot be read', sub { clean_official(fetch("/nodes/$local/aplinfo")) });

for my $kind (qw(lxc qemu)) {
    my @guests = grep { !$_->{template} } @{ fetch("/nodes/$local/$kind") };
    my ($guest) = ((grep { $_->{status} eq 'running' } @guests), @guests);
    if (!$guest) {
        print "Left out the samples of $kind: this node has none.\n";
        next;
    }
    my $base = "/nodes/$local/$kind/$guest->{vmid}";
    optional("$kind-config", 'it cannot be read', sub { clean_config(fetch("$base/config")) });
    optional("$kind-pending", 'it cannot be read', sub { clean_pending(fetch("$base/pending")) });
    optional("$kind-snapshots", 'it cannot be read', sub { clean_snapshots(fetch("$base/snapshot")) });
    if ($kind eq 'lxc') {
        optional('lxc-interfaces', 'it needs a running container',
            sub { clean_interfaces(fetch("$base/interfaces")) });
    } else {
        optional('agent-interfaces', 'it needs a running VM with the guest agent',
            sub { +{ result => clean_interfaces(fetch("$base/agent/network-get-interfaces")->{result}) } });
    }
}

my ($task) = grep { ($_->{status} // '') eq 'OK' }
    @{ fetch("/nodes/$local/tasks", '--source', 'all', '--limit', '20') };
if ($task) {
    my $base = "/nodes/$local/tasks/$task->{upid}";
    optional('task-status', 'it cannot be read', sub {
        my $status = fetch("$base/status");
        my ($clean) = @{ clean_tasks([{ %$status, status => 'OK' }]) };
        return { %$clean, status => 'stopped', exitstatus => 'OK' };
    });
    optional('task-log', 'it cannot be read', sub { clean_task_log(fetch("$base/log")) });
}

my $records = eval { fetch("/nodes/$local/journal", '--lastentries', '20', '--structured', '1') };
if ($records) {
    $files{'journal-structured'} = clean_records($records);
} else {
    print "This node has no log levels. They need Proxmox VE 9.2.4 or newer.\n";
}

mkdir $out or die "Cannot create '$out': $!\n";
for my $name (sort keys %files) {
    open(my $file, '>', "$out/$name.json") or die "Cannot write $out/$name.json: $!\n";
    print $file JSON->new->utf8->pretty->canonical->encode($files{$name});
    close($file) or die "Cannot write $out/$name.json: $!\n";
}
print "Saved in ./$out. Read the files before you share them.\n";
