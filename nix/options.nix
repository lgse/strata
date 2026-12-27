# The options the NixOS and Home Manager modules share.
self:
{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.programs.strata;
  system = pkgs.stdenv.hostPlatform.system;
in
{
  enable = lib.mkEnableOption "Strata, a keyboard-first file manager";

  package = lib.mkOption {
    type = lib.types.package;
    default =
      if cfg.rarSupport then
        pkgs.callPackage ../package.nix {
          rarSupport = true;
          buildCommit = self.shortRev or self.dirtyShortRev or null;
        }
      else
        self.packages.${system}.default;
    defaultText = lib.literalExpression "inputs.strata.packages.\${pkgs.stdenv.hostPlatform.system}.default";
    description = ''
      The Strata package to install. The default is the one the flake builds against its own
      locked nixpkgs, which is the build the binary cache serves. A package from
      `overlays.default`, or from an input whose nixpkgs follows yours, compiles locally.
    '';
  };

  rarSupport = lib.mkOption {
    type = lib.types.bool;
    default = false;
    description = ''
      Build Strata with the non-free UnRAR library, so RAR archives extract and CBR covers
      preview. This changes the default of {option}`programs.strata.package` to a build from
      source against your nixpkgs, which must allow unfree software. It has no effect on a
      package you set yourself.
    '';
  };

  fileChooserPortal = {
    enable = lib.mkEnableOption "Strata as the file chooser that portal-aware applications open";

    fallbackBackends = lib.mkOption {
      type = lib.types.listOf lib.types.str;
      default = [ "*" ];
      example = [ "gtk" ];
      description = ''
        The portal backends listed after `strata` for the file chooser, which the portal
        frontend picks when Strata's own is missing. `*` accepts any installed backend.
      '';
    };
  };

  fileManagerService.enable = lib.mkOption {
    type = lib.types.bool;
    default = false;
    description = ''
      Whether Strata provides the `org.freedesktop.FileManager1` bus name, which applications
      call to show a file in its folder. Leave it off when the desktop's own file manager
      should keep answering.
    '';
  };

  defaultFileManager = lib.mkEnableOption "Strata as the default application for folders";
}
