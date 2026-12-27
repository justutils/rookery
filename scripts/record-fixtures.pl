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
);

mkdir $out or die "Cannot create '$out': $!\n";
for my $name (sort keys %files) {
    open(my $file, '>', "$out/$name.json") or die "Cannot write $out/$name.json: $!\n";
    print $file JSON->new->utf8->pretty->canonical->encode($files{$name});
    close($file) or die "Cannot write $out/$name.json: $!\n";
}
print "Saved in ./$out. Read the files before you share them.\n";
