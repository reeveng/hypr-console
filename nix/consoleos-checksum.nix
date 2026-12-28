{ nativeTest, ... }:
{
  imports = [ ./consoleos.nix ];
  test.program = nativeTest ../crates/console-operating-system-consoleos/distribution/checksum.rs;
}
