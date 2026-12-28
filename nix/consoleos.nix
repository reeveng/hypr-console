{ consolePackages, ... }:
{
  imports = [ ../configuration.nix ];
  environment.systemPackages = [ consolePackages.probeV1 ];
}
