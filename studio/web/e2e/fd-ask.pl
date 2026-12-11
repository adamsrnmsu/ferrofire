#!/usr/bin/perl
# One request to a ZMTP REP socket (the field device control port) and its reply on stdout. Stands in for the terminal UI:
#   perl fd-ask.pl 127.0.0.3:1340 'BY=ryan;WRITE=var_start:true'
# ZMTP 3.0, NULL mechanism, REQ socket: an empty frame, then the request; the reply has the same shape.
use strict; use warnings; use IO::Socket::INET;
my ($addr, $req) = @ARGV;
my $s = IO::Socket::INET->new(PeerAddr => $addr, Timeout => 5) or die "connect $addr: $!\n";
sub rd { my $n = shift; my $b = ''; while (length $b < $n) { read($s, my $c, $n - length $b) or die "closed\n"; $b .= $c } $b }
sub frame { my ($flags, $body) = @_; pack("CC", $flags, length $body) . $body }
print $s "\xff" . ("\0" x 8) . "\x7f" . pack("CC", 3, 0) . "NULL" . ("\0" x 16) . ("\0" x 32);
rd(64);
my $ready = "\5READY" . "\x0bSocket-Type" . pack("N", 3) . "REQ";
print $s frame(4, $ready);
sub next_frame { my ($f) = unpack("C", rd(1)); my $l = $f & 2 ? unpack("Q>", rd(8)) : unpack("C", rd(1)); ($f, rd($l)) }
next_frame();
print $s frame(1, '') . frame(0, "$req\0");
my ($f, $b);
do { ($f, $b) = next_frame() } while ($f & 1 or $b eq '');
$b =~ s/\0$//;
print "$b\n";
