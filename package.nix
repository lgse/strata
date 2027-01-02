{
  lib,
  stdenv,
  stdenvAdapters,
  rustPlatform,
  rustc,
  runCommand,
  pkg-config,
  wrapGAppsNoGuiHook,
  aws-lc,
  glib,
  fontconfig,
  gdk-pixbuf,
  gsettings-desktop-schemas,
  librsvg,
  libxkbcommon,
  wayland,
  vulkan-loader,
  libpulseaudio,
  alsa-lib,
  libx11,
  libxcursor,
  libxi,
  libxrandr,
  libxcb,
  bubblewrap,
  ffmpeg,
  ffmpegthumbnailer,
  imagemagick,
  libraw,
  squashfsTools,
  util-linux,
  coreutils,
  xdg-utils,
  craneLib ? null,
  useMold ? true,
  onlineSupport ? true,
  previewsSupport ? true,
  pluginsSupport ? true,
  rarSupport ? false,
  x11Support ? true,
  kdeBlurSupport ? true,
  cpuBootSupport ? true,
  lto ? null,
  codegenUnits ? null,
  optLevel ? null,
  debug ? null,
  buildCommit ? null,
}:
let
  manifest = builtins.fromTOML (builtins.readFile ./Cargo.toml);
  runeVersion = manifest.workspace.dependencies.rune.version;
  minimumRust = manifest.workspace.package.rust-version;

  helpers = [
    squashfsTools
    util-linux
    coreutils
    fontconfig
  ]
  ++ lib.optionals previewsSupport [
    ffmpeg
    ffmpegthumbnailer
    imagemagick
    libraw
  ];

  # Loaded at run time, by name: the window system's client libraries, the GPU loader,
  # Fontconfig, and (when previews are enabled) the sound servers' client libraries.
  loadedLibraries = [
    wayland
    libxkbcommon
    vulkan-loader
    fontconfig
  ]
  ++ lib.optionals previewsSupport [
    libpulseaudio
    alsa-lib
  ]
  ++ lib.optionals x11Support [
    libx11
    libxcursor
    libxi
    libxrandr
    libxcb
  ];

  buildFeatures =
    lib.optional onlineSupport "online"
    ++ lib.optional previewsSupport "previews"
    ++ lib.optional pluginsSupport "plugins"
    ++ lib.optional rarSupport "rar"
    ++ lib.optional x11Support "x11"
    ++ lib.optional kdeBlurSupport "kde-blur"
    ++ lib.optional cpuBootSupport "cpu-boot";

  profileEnv =
    lib.optionalAttrs (lto != null) {
      CARGO_PROFILE_RELEASE_LTO = if builtins.isBool lto then (if lto then "true" else "false") else lto;
    }
    // lib.optionalAttrs (codegenUnits != null) {
      CARGO_PROFILE_RELEASE_CODEGEN_UNITS = toString codegenUnits;
    }
    // lib.optionalAttrs (optLevel != null) {
      CARGO_PROFILE_RELEASE_OPT_LEVEL = toString optLevel;
    }
    // lib.optionalAttrs (debug != null) {
      CARGO_PROFILE_RELEASE_DEBUG =
        if builtins.isBool debug then (if debug then "true" else "false") else toString debug;
    };

  runtimeEnv = {
    STRATA_BUILD_COMMIT = buildCommit;
    STRATA_SANDBOX_ROOT = "/nix/store";
    STRATA_INTEGRATIONS = "package";
    STRATA_TRUSTED_COMMAND_PATH = lib.makeBinPath (
      helpers
      ++ [
        bubblewrap
        xdg-utils
      ]
    );
    STRATA_SANDBOX_PATH = lib.makeBinPath helpers;
    STRATA_SANDBOX_PRLIMIT = "${lib.getBin util-linux}/bin/prlimit";
    STRATA_SANDBOX_GDK_PIXBUF_MODULE_FILE = "${librsvg}/lib/gdk-pixbuf-2.0/2.10.0/loaders.cache";
  };

  src = lib.fileset.toSource {
    root = ./.;
    fileset = lib.fileset.unions [
      ./Cargo.toml
      ./Cargo.lock
      ./src
      ./crates
      ./data
      ./integrations
      ./LICENSE
      ./THIRD_PARTY_LICENSES.md
    ];
  };

  # Only Cargo manifests feed `craneLib.buildDepsOnly`, so editing Rust sources or data
  # assets reuses cached dependency artifacts (`rune-*` and third-party crates).
  depsSrc = lib.fileset.toSource {
    root = ./.;
    fileset = lib.fileset.fileFilter (file: file.name == "Cargo.toml" || file.name == "Cargo.lock") ./.;
  };

  nativeBuildInputs = [
    pkg-config
    wrapGAppsNoGuiHook
  ];

  buildInputs = lib.optional onlineSupport aws-lc ++ [
    glib
    gdk-pixbuf
    gsettings-desktop-schemas
    libxkbcommon
  ];

  postInstall = ''
    install -Dm644 data/io.github.lgse.Strata.desktop \
      "$out/share/applications/io.github.lgse.Strata.desktop"
    substituteInPlace "$out/share/applications/io.github.lgse.Strata.desktop" \
      --replace-fail 'Exec=strata' "Exec=$out/bin/strata"
    install -Dm644 data/icons/scalable/apps/io.github.lgse.Strata.svg \
      "$out/share/icons/hicolor/scalable/apps/io.github.lgse.Strata.svg"
    install -Dm644 data/io.github.lgse.Strata.FileManager1.service \
      "$out/share/strata/io.github.lgse.Strata.FileManager1.service"
    substituteInPlace "$out/share/strata/io.github.lgse.Strata.FileManager1.service" \
      --replace-fail /usr/bin/strata "$out/bin/strata"
    ${lib.optionalString pluginsSupport ''cp -r data/plugins "$out/share/strata/plugins"''}
    install -Dm644 ${./nix/install-source.toml} "$out/share/strata/install-source.toml"
    install -Dm644 LICENSE "$out/share/licenses/strata/LICENSE"
    install -Dm644 THIRD_PARTY_LICENSES.md "$out/share/licenses/strata/THIRD_PARTY_LICENSES.md"
  '';

  # After the fixup phase has shrunk the run path to what the binary links.
  postFixup = ''
    patchelf --add-rpath "${lib.makeLibraryPath loadedLibraries}" "$out/bin/.strata-wrapped"
  '';

  # A derivation holding only service files that point at the finished package, so
  # a configuration enables each integration deliberately instead of every install
  # of the package claiming the FileManager1 bus name.
  integrationFiles =
    name: strata: files:
    runCommand "strata-${name}" { strata = lib.getExe strata; } (
      lib.concatMapStrings (
        { source, target }:
        ''
          install -Dm644 ${source} "$out/${target}"
          substituteInPlace "$out/${target}" \
            --replace-quiet /usr/bin/strata "$strata" \
            --replace-quiet @STRATA_EXECUTABLE@ "$strata"
        ''
      ) files
    );

  mkPassthru =
    pkg: extra:
    {
      # For the development shell, which runs a cargo-built binary outside this package.
      runtimeHelpers = helpers ++ [
        bubblewrap
        xdg-utils
      ];
      runtimeLibraries = loadedLibraries;
      fileChooserPortal = integrationFiles "file-chooser-portal" pkg [
        {
          source = ./data/portal/strata.portal;
          target = "share/xdg-desktop-portal/portals/strata.portal";
        }
        {
          source = ./data/portal/org.freedesktop.impl.portal.desktop.strata.service.in;
          target = "share/dbus-1/services/org.freedesktop.impl.portal.desktop.strata.service";
        }
      ];
      fileManagerService = integrationFiles "file-manager-service" pkg [
        {
          source = ./data/io.github.lgse.Strata.FileManager1.service;
          target = "share/dbus-1/services/io.github.lgse.Strata.FileManager1.service";
        }
      ];
    }
    // extra;

  meta = {
    inherit (manifest.package) description;
    homepage = "https://github.com/lgse/strata";
    license = [ lib.licenses.mit ] ++ lib.optional rarSupport lib.licenses.unfreeRedistributable;
    platforms = [
      "x86_64-linux"
      "aarch64-linux"
    ];
    mainProgram = "strata";
  };

  effectiveStdenv = if useMold then stdenvAdapters.useMoldLinker stdenv else stdenv;

  effectiveCraneLib =
    if craneLib == null then
      null
    else if useMold then
      craneLib.overrideScope (
        _final: _prev: {
          stdenvSelector = p: p.stdenvAdapters.useMoldLinker p.stdenv;
        }
      )
    else
      craneLib;

  # Rune, Darkline and their patched forks are git dependencies, pinned by rev in the lock.
  importedCargoLock = rustPlatform.importCargoLock {
    lockFile = ./Cargo.lock;
    allowBuiltinFetchGit = true;
  };

  # rune-fx includes a shader from its sibling crate by relative path, which holds in Rune's
  # workspace and under `cargo vendor`, where the folder is named `rune`. Here each crate is
  # vendored as `name-version`.
  cargoVendorDir = runCommand "strata-cargo-vendor-dir" { } ''
    mkdir -p "$out"
    ln -s ${importedCargoLock}/* "$out/"
    ln -s rune-${runeVersion} "$out/rune"
    substitute "${importedCargoLock}/.cargo/config.toml" "$out/config.toml" \
      --replace-fail 'directory = "cargo-vendor-dir"' "directory = \"$out\""
  '';

  cargoExtraArgs = lib.concatStringsSep " " (
    [
      "--locked"
      "--no-default-features"
    ]
    ++ lib.optionals (buildFeatures != [ ]) [
      "--features"
      (lib.concatStringsSep "," buildFeatures)
    ]
  );

  craneCommonArgs = {
    pname = "strata";
    version = manifest.package.version;
    inherit
      cargoVendorDir
      cargoExtraArgs
      nativeBuildInputs
      buildInputs
      ;
    # Workspace tests run separately via `mise run test` / `mise run test-platform` / `./scripts/qa.sh`.
    doCheck = false;
  }
  // profileEnv;

  cargoArtifacts = effectiveCraneLib.buildDepsOnly (
    craneCommonArgs
    // {
      dummySrc = effectiveCraneLib.mkDummySrc { src = depsSrc; };
      cargoCheckCommand = "true";
      dontWrapGApps = true;
    }
  );

  cranePackage = effectiveCraneLib.buildPackage (
    craneCommonArgs
    // runtimeEnv
    // {
      inherit
        src
        cargoArtifacts
        postInstall
        postFixup
        meta
        ;
      passthru = mkPassthru cranePackage { inherit cargoArtifacts; };
    }
  );

  buildRustPackageWithStdenv = rustPlatform.buildRustPackage.override {
    stdenv = effectiveStdenv;
  };

  rustPlatformPackage = buildRustPackageWithStdenv (
    finalAttrs:
    {
      pname = "strata";
      version = manifest.package.version;
      inherit
        src
        buildFeatures
        nativeBuildInputs
        buildInputs
        postInstall
        postFixup
        meta
        ;
      cargoLock = {
        lockFile = ./Cargo.lock;
        # Rune, Darkline and their patched forks are git dependencies, pinned by rev in the lock.
        allowBuiltinFetchGit = true;
      };
      buildNoDefaultFeatures = true;

      # rune-fx includes a shader from its sibling crate by relative path, which holds in Rune's
      # workspace and under `cargo vendor`, where the folder is named `rune`. Here each crate is
      # vendored as `name-version`.
      preBuild = ''
        ln -s rune-${runeVersion} "$NIX_BUILD_TOP/cargo-vendor-dir/rune"
      '';

      # Workspace tests run separately via `mise run test` / `mise run test-platform` / `./scripts/qa.sh`.
      doCheck = false;

      passthru = mkPassthru finalAttrs.finalPackage { };
    }
    // profileEnv
    // runtimeEnv
  );
in
assert lib.assertMsg (lib.versionAtLeast rustc.version minimumRust) ''
  Strata needs Rust ${minimumRust} or newer, and this nixpkgs has ${rustc.version}.
  Build it against nixos-unstable: drop `inputs.strata.inputs.nixpkgs.follows`, or point it at
  an input that tracks nixos-unstable.
'';
if effectiveCraneLib != null then cranePackage else rustPlatformPackage
