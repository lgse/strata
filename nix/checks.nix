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
  strataMinimal = self.packages.${system}.strata-minimal;
  everything = {
    programs.strata = {
      enable = true;
      fileChooserPortal.enable = true;
      fileManagerService.enable = true;
      defaultFileManager = true;
    };
  };
  minimalConfigured = {
    programs.strata = {
      enable = true;
      features = {
        online = false;
        previews = false;
        plugins = false;
      };
      settings = {
        browser_mode = "columns";
        terminal = "ghostty";
      };
      themes = {
        inline-dark = {
          name = "Inline Dark";
          background = "#161616";
          surface = "#262626";
          accent = "#78a9ff";
          border = "#393939";
          text = "#f2f4f8";
        };
        from-drv = pkgs.writeText "from-drv.toml" ''
          name = "From Derivation"
        '';
      };
      fileChooserPortal.enable = true;
      fileManagerService.enable = true;
    };
  };
  customBuildConfigured = {
    programs.strata = {
      enable = true;
      features = {
        online = false;
        previews = false;
        plugins = false;
        x11 = false;
        kdeBlur = false;
        cpuBoot = false;
      };
      build = {
        lto = false;
        codegenUnits = 256;
        optLevel = 2;
        debug = 0;
      };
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

  nixosMinimal =
    (nixpkgs.lib.nixosSystem {
      inherit system;
      modules = [
        self.nixosModules.default
        minimalConfigured
        {
          boot.isContainer = true;
          system.stateVersion = lib.trivial.release;
        }
      ];
    }).config;

  nixosCustomBuild =
    (nixpkgs.lib.nixosSystem {
      inherit system;
      modules = [
        self.nixosModules.default
        customBuildConfigured
        {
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
  homeStubOptions = {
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
  };
  home =
    (lib.evalModules {
      specialArgs = { inherit pkgs; };
      modules = [
        self.homeManagerModules.default
        everything
        { programs.strata.udiskieUnlock.enable = true; }
        homeStubOptions
      ];
    }).config;
  homeMinimal =
    (lib.evalModules {
      specialArgs = { inherit pkgs; };
      modules = [
        self.homeManagerModules.default
        minimalConfigured
        { programs.strata.udiskieUnlock.enable = true; }
        homeStubOptions
      ];
    }).config;
  homeCustomBuild =
    (lib.evalModules {
      specialArgs = { inherit pkgs; };
      modules = [
        self.homeManagerModules.default
        customBuildConfigured
        homeStubOptions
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
    "NixOS minimal features select strata-minimal" =
      nixosMinimal.programs.strata.package == strataMinimal;
    "NixOS custom build/platform options configure local crane build" =
      let
        pkg = nixosCustomBuild.programs.strata.package;
      in
      pkg != strata
      && pkg != strataMinimal
      && pkg ? cargoArtifacts
      && pkg.CARGO_PROFILE_RELEASE_LTO == "false"
      && pkg.CARGO_PROFILE_RELEASE_CODEGEN_UNITS == "256"
      && pkg.CARGO_PROFILE_RELEASE_OPT_LEVEL == "2"
      && pkg.CARGO_PROFILE_RELEASE_DEBUG == "0"
      && !(lib.elem pkgs.libx11 pkg.runtimeLibraries)
      && !(lib.elem pkgs.libpulseaudio pkg.runtimeLibraries);
    "Home Manager custom build/platform options configure local crane build" =
      let
        pkg = homeCustomBuild.programs.strata.package;
      in
      pkg != strata
      && pkg != strataMinimal
      && pkg ? cargoArtifacts
      && pkg.CARGO_PROFILE_RELEASE_LTO == "false"
      && pkg.CARGO_PROFILE_RELEASE_CODEGEN_UNITS == "256"
      && pkg.CARGO_PROFILE_RELEASE_OPT_LEVEL == "2"
      && pkg.CARGO_PROFILE_RELEASE_DEBUG == "0";
    "NixOS settings/themes wrap finalPackage" =
      nixosMinimal.programs.strata.finalPackage != strataMinimal
      && lib.elem nixosMinimal.programs.strata.finalPackage nixosMinimal.environment.systemPackages
      && lib.elem nixosMinimal.programs.strata.finalPackage.fileChooserPortal nixosMinimal.xdg.portal.extraPortals
      && lib.elem nixosMinimal.programs.strata.finalPackage.fileManagerService nixosMinimal.services.dbus.packages;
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
    "Home Manager minimal features select strata-minimal and wrap finalPackage" =
      homeMinimal.programs.strata.package == strataMinimal
      && homeMinimal.programs.strata.finalPackage != strataMinimal
      && lib.elem homeMinimal.programs.strata.finalPackage homeMinimal.home.packages
      && lib.elem homeMinimal.programs.strata.finalPackage.fileChooserPortal homeMinimal.xdg.portal.extraPortals
      && lib.elem homeMinimal.programs.strata.finalPackage.fileManagerService homeMinimal.dbus.packages
      &&
        lib.head homeMinimal.services.udiskie.settings.program_options.event_hook
        == lib.getExe homeMinimal.programs.strata.finalPackage;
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
