# Evaluates both modules with every integration on and fails when one stops reaching the
# option it is meant to set. Nothing here builds a system.
{
  self,
  nixpkgs,
  pkgs,
}:
let
  inherit (pkgs) lib;
  system = pkgs.stdenv.hostPlatform.system;
  strata = self.packages.${system}.default;
  everything = {
    programs.strata = {
      enable = true;
      fileChooserPortal.enable = true;
      fileManagerService.enable = true;
      defaultFileManager = true;
    };
  };
  chooser = "org.freedesktop.impl.portal.FileChooser";
  desktopId = "io.github.lgse.Strata.desktop";

  nixos =
    (nixpkgs.lib.nixosSystem {
      inherit system;
      modules = [
        self.nixosModules.default
        everything
        {
          # A container needs no boot loader or root file system to evaluate.
          boot.isContainer = true;
          system.stateVersion = lib.trivial.release;
        }
      ];
    }).config;

  # Home Manager is not an input of this flake, so the options the module sets are declared
  # here by name and type.
  anything = lib.mkOption {
    type = lib.types.attrsOf lib.types.anything;
    default = { };
  };
  # As both NixOS and Home Manager type a portal preference: one value, written as a list.
  backends =
    with lib.types;
    coercedTo (either (listOf str) str) (value: lib.concatStringsSep ";" (lib.toList value)) str;
  packages = lib.mkOption {
    type = lib.types.listOf lib.types.package;
    default = [ ];
  };
  home =
    (lib.evalModules {
      specialArgs = { inherit pkgs; };
      modules = [
        self.homeManagerModules.default
        everything
        { programs.strata.udiskieUnlock.enable = true; }
        {
          options = {
            home.packages = packages;
            dbus.packages = packages;
            xdg.portal = {
              enable = lib.mkEnableOption "portals";
              extraPortals = packages;
              config = lib.mkOption {
                type = lib.types.attrsOf (lib.types.attrsOf backends);
                default = { };
              };
            };
            xdg.mimeApps = {
              enable = lib.mkEnableOption "mimeapps.list";
              defaultApplications = lib.mkOption {
                type = lib.types.attrsOf (lib.types.listOf lib.types.str);
                default = { };
              };
            };
            services.udiskie = {
              enable = lib.mkEnableOption "udiskie";
              settings = anything;
            };
          };
        }
      ];
    }).config;

  expectations = {
    "NixOS installs the package" = lib.elem strata nixos.environment.systemPackages;
    "NixOS turns on GVfs and UDisks" = nixos.services.gvfs.enable && nixos.services.udisks2.enable;
    "NixOS registers the chooser portal" =
      lib.elem strata.fileChooserPortal nixos.xdg.portal.extraPortals
      && nixos.xdg.portal.config.common.${chooser} == "strata;*";
    "NixOS registers the FileManager1 service" =
      lib.elem strata.fileManagerService nixos.services.dbus.packages;
    "NixOS makes Strata the folder handler" =
      nixos.xdg.mime.defaultApplications."inode/directory" == desktopId;
    "Home Manager installs the package" = lib.elem strata home.home.packages;
    "Home Manager registers the chooser portal" =
      lib.elem strata.fileChooserPortal home.xdg.portal.extraPortals
      && home.xdg.portal.config.common.${chooser} == "strata;*";
    "Home Manager registers the FileManager1 service" =
      lib.elem strata.fileManagerService home.dbus.packages;
    "Home Manager makes Strata the folder handler" =
      home.xdg.mimeApps.enable
      && home.xdg.mimeApps.defaultApplications."inode/directory" == [ desktopId ];
    "Home Manager points udiskie at Strata" =
      home.services.udiskie.enable
      && lib.head home.services.udiskie.settings.program_options.event_hook == lib.getExe strata
      && !(lib.head home.services.udiskie.settings.device_config).automount;
  };
  failed = lib.attrNames (lib.filterAttrs (_: held: !held) expectations);
in
pkgs.runCommand "strata-modules"
  {
    failed = lib.concatLines failed;
    passAsFile = [ "failed" ];
  }
  ''
    if [ -s "$failedPath" ]; then
      echo "These module expectations do not hold:" >&2
      cat "$failedPath" >&2
      exit 1
    fi
    touch "$out"
  ''
