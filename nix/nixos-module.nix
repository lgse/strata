{ self, crane }:
{
  config,
  lib,
  pkgs,
  ...
}@args:
let
  cfg = config.programs.strata;
in
{
  _file = ./nixos-module.nix;

  options.programs.strata = import ./options.nix { inherit self crane; } args;

  config = lib.mkIf cfg.enable (
    lib.mkMerge [
      {
        environment.systemPackages = [ cfg.finalPackage ];
        # Network shares and the sidebar's disks need these two services.
        services.gvfs.enable = lib.mkDefault true;
        services.udisks2.enable = lib.mkDefault true;
      }
      (lib.mkIf cfg.fileChooserPortal.enable {
        xdg.portal = {
          enable = true;
          extraPortals = [ cfg.finalPackage.fileChooserPortal ];
          config.common."org.freedesktop.impl.portal.FileChooser" = [
            "strata"
          ]
          ++ cfg.fileChooserPortal.fallbackBackends;
        };
      })
      (lib.mkIf cfg.fileManagerService.enable {
        services.dbus.packages = [ cfg.finalPackage.fileManagerService ];
      })
      (lib.mkIf cfg.defaultFileManager {
        xdg.mime.defaultApplications."inode/directory" = "io.github.lgse.Strata.desktop";
      })
    ]
  );
}
