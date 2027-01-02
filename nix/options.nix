# The options the NixOS and Home Manager modules share.
{ self, crane }:
{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.programs.strata;
  system = pkgs.stdenv.hostPlatform.system;
  tomlFormat = pkgs.formats.toml { };
  effectiveRar = cfg.features.rar || cfg.rarSupport;
  isDefaultBuild =
    cfg.build.lto == null
    && cfg.build.codegenUnits == null
    && cfg.build.optLevel == null
    && cfg.build.debug == null
    && cfg.build.useMold;
  isDefaultFeatures =
    cfg.features.online
    && cfg.features.previews
    && cfg.features.plugins
    && !effectiveRar
    && cfg.features.x11
    && cfg.features.kdeBlur
    && cfg.features.cpuBoot;
  isMinimalFeatures =
    !cfg.features.online
    && !cfg.features.previews
    && !cfg.features.plugins
    && !effectiveRar
    && cfg.features.x11
    && cfg.features.kdeBlur
    && cfg.features.cpuBoot;
in
{
  enable = lib.mkEnableOption "Strata, a keyboard-first file manager";

  features = {
    online = lib.mkOption {
      type = lib.types.bool;
      default = true;
      description = ''
        Compile Strata with online features (in-app update checks/installs, online Extras
        catalog downloads, and HTTP URL downloads in the file chooser). Disabling this drops
        `ureq` and `aws-lc` from the build.
      '';
    };

    previews = lib.mkOption {
      type = lib.types.bool;
      default = true;
      description = ''
        Compile Strata with rich document/media previews (PDF, Office, spreadsheets, LaTeX,
        Mermaid, SVG, 3D models, GPS routes, Rune audio output via `rune/media`, and external
        ffmpeg/ImageMagick/libraw helpers). Basic text, code, and raster image previews remain
        available when disabled.
      '';
    };

    plugins = lib.mkOption {
      type = lib.types.bool;
      default = true;
      description = ''
        Compile Strata with the embedded Luau plugin runtime (`mlua`) and bundled plugins.
      '';
    };

    rar = lib.mkOption {
      type = lib.types.bool;
      default = false;
      description = ''
        Build Strata with the non-free UnRAR library, so RAR archives extract and CBR covers
        preview. Requires unfree packages to be allowed in nixpkgs.
      '';
    };

    x11 = lib.mkOption {
      type = lib.types.bool;
      default = true;
      description = ''
        Compile Strata with X11 backend support (`rune/x11` and `strata-platform/x11`).
        Disabling this drops `rune-x11`, `x11rb`, and X11 runtime client libraries for
        Wayland-only builds.
      '';
    };

    kdeBlur = lib.mkOption {
      type = lib.types.bool;
      default = true;
      description = ''
        Compile Strata with KDE Plasma backdrop blur support (`rune/kde-blur`).
      '';
    };

    cpuBoot = lib.mkOption {
      type = lib.types.bool;
      default = true;
      description = ''
        Compile Strata with Rune's CPU fallback renderer (`rune/cpu-boot`) for environments
        without a usable GPU.
      '';
    };
  };

  build = {
    lto = lib.mkOption {
      type = lib.types.nullOr (
        lib.types.either lib.types.bool (
          lib.types.enum [
            "off"
            "thin"
            "fat"
          ]
        )
      );
      default = null;
      example = false;
      description = ''
        Override `CARGO_PROFILE_RELEASE_LTO` when building Strata locally. `null` (default)
        keeps upstream `Cargo.toml`'s `[profile.release]` setting (`lto = true`). Setting
        `false`/`"off"` or `"thin"` significantly speeds up local compilation and lowers peak
        link memory usage, at the cost of building locally instead of using the binary cache.
      '';
    };

    codegenUnits = lib.mkOption {
      type = lib.types.nullOr lib.types.ints.positive;
      default = null;
      example = 256;
      description = ''
        Override `CARGO_PROFILE_RELEASE_CODEGEN_UNITS` when building Strata locally. `null`
        (default) keeps `Cargo.toml`'s `[profile.release]` setting (`codegen-units = 1`).
        Higher values (such as `16` or `256`) parallelize LLVM codegen across CPU cores.
      '';
    };

    optLevel = lib.mkOption {
      type = lib.types.nullOr (
        lib.types.enum [
          0
          1
          2
          3
          "0"
          "1"
          "2"
          "3"
          "s"
          "z"
        ]
      );
      default = null;
      example = 2;
      description = ''
        Override `CARGO_PROFILE_RELEASE_OPT_LEVEL` when building Strata locally. `null`
        (default) keeps Cargo's release default (`3`).
      '';
    };

    debug = lib.mkOption {
      type = lib.types.nullOr (
        lib.types.either lib.types.bool (
          lib.types.enum [
            0
            1
            2
            "none"
            "line-directives-only"
            "line-tables-only"
            "limited"
            "full"
          ]
        )
      );
      default = null;
      example = 0;
      description = ''
        Override `CARGO_PROFILE_RELEASE_DEBUG` when building Strata locally. `null` (default)
        keeps Cargo's release default.
      '';
    };

    useMold = lib.mkOption {
      type = lib.types.bool;
      default = true;
      description = ''
        Link Strata with `mold` via `stdenvAdapters.useMoldLinker` (enabled by default for
        faster linking with no runtime behavior change).
      '';
    };
  };

  package = lib.mkOption {
    type = lib.types.package;
    default =
      if isDefaultBuild && isDefaultFeatures then
        self.packages.${system}.default
      else if isDefaultBuild && isMinimalFeatures then
        self.packages.${system}.strata-minimal
      else
        pkgs.callPackage ../package.nix {
          craneLib = crane.mkLib pkgs;
          onlineSupport = cfg.features.online;
          previewsSupport = cfg.features.previews;
          pluginsSupport = cfg.features.plugins;
          rarSupport = effectiveRar;
          x11Support = cfg.features.x11;
          kdeBlurSupport = cfg.features.kdeBlur;
          cpuBootSupport = cfg.features.cpuBoot;
          inherit (cfg.build)
            lto
            codegenUnits
            optLevel
            debug
            useMold
            ;
          buildCommit = self.shortRev or self.dirtyShortRev or null;
        };
    defaultText = lib.literalExpression "inputs.strata.packages.\${pkgs.stdenv.hostPlatform.system}.default";
    description = ''
      The base Strata package to install. Defaults to the flake's prebuilt `default` or
      `strata-minimal` package when `programs.strata.features` and `programs.strata.build`
      match those presets, or builds `package.nix` locally for custom feature or build-profile
      combinations.
    '';
  };

  finalPackage = lib.mkOption {
    type = lib.types.package;
    readOnly = true;
    default = import ./wrap-package.nix {
      inherit pkgs lib;
      inherit (cfg) package settings themes;
    };
    defaultText = lib.literalExpression "config.programs.strata.package";
    description = ''
      The final Strata package after applying declarative `settings` and `themes` wrapper
      environment defaults (identical to `package` when neither is set).
    '';
  };

  settings = lib.mkOption {
    type = tomlFormat.type;
    default = { };
    example = lib.literalExpression ''
      {
        browser_mode = "columns";
        browser_density = "compact";
        terminal = "ghostty";
        check_for_updates = false;
      }
    '';
    description = ''
      Declarative `settings.toml` attributes passed to Strata via `STRATA_CONFIG`. When set,
      the generated file lives in the Nix store and Strata treats it as read-only without
      needing Home Manager or dotfile managers.
    '';
  };

  themes = lib.mkOption {
    type = lib.types.attrsOf (
      lib.types.oneOf [
        lib.types.package
        lib.types.path
        tomlFormat.type
      ]
    );
    default = { };
    example = lib.literalExpression ''
      {
        my-theme = {
          name = "My Theme";
          background = "#161616";
          surface = "#262626";
          accent = "#78a9ff";
          border = "#393939";
          text = "#f2f4f8";
        };
      }
    '';
    description = ''
      Declarative custom themes installed as `<name>.toml` in a Nix store directory passed to
      Strata via `STRATA_THEMES_DIR` (replaces `~/.config/strata/themes`). Each value may be
      either an attribute set serialized to TOML or a path/derivation to an existing `.toml`
      file.
    '';
  };

  rarSupport = lib.mkOption {
    type = lib.types.bool;
    default = false;
    description = ''
      Alias for `programs.strata.features.rar`. Build Strata with the non-free UnRAR library,
      so RAR archives extract and CBR covers preview. It has no effect on a package you set
      yourself.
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
