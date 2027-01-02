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
  _file = ./home-module.nix;

  options.programs.strata = import ./options.nix { inherit self crane; } args // {
    udiskieUnlock.enable = lib.mkOption {
      type = lib.types.bool;
      default = false;
      description = ''
        Whether udiskie hands encrypted disks to Strata's unlock prompt. This also turns on
        {option}`services.udiskie.enable` unless you set it yourself.
      '';
    };
  };

  config = lib.mkIf cfg.enable (
    lib.mkMerge [
      {
        home.packages = [ cfg.finalPackage ];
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
        dbus.packages = [ cfg.finalPackage.fileManagerService ];
      })
      (lib.mkIf cfg.defaultFileManager {
        xdg.mimeApps = {
          enable = true;
          defaultApplications."inode/directory" = [ "io.github.lgse.Strata.desktop" ];
        };
      })
      (lib.mkIf cfg.udiskieUnlock.enable {
        services.udiskie = {
          enable = lib.mkDefault true;
          settings = {
            program_options = {
              event_hook = [
                (lib.getExe cfg.finalPackage)
                "--udiskie-hook"
                "{event}"
                "{id_usage}"
                "{device_file}"
                "{id_uuid}"
              ];
              password_prompt = false;
            };
            device_config = lib.mkBefore [
              {
                is_luks = true;
                automount = false;
              }
            ];
          };
        };
      })
    ]
  );
}
