# Wraps a Strata package with default `STRATA_CONFIG` and `STRATA_THEMES_DIR` environment
# variables when `settings` or `themes` are configured in a NixOS or Home Manager module.
{
  pkgs,
  lib,
  package,
  settings ? { },
  themes ? { },
}:
let
  tomlFormat = pkgs.formats.toml { };
  hasSettings = settings != { };
  hasThemes = themes != { };

  settingsFile = lib.optionalString hasSettings (
    toString (tomlFormat.generate "strata-settings.toml" settings)
  );

  # Install theme files as regular files rather than symlinks into `/nix/store`, so Strata's
  # custom theme watcher does not install an inotify watch on `/nix/store`.
  themesDir =
    if hasThemes then
      pkgs.runCommand "strata-themes" { } (
        "mkdir -p \"$out\"\n"
        + lib.concatStrings (
          lib.mapAttrsToList (
            name: value:
            let
              stem = lib.removeSuffix ".toml" name;
              source =
                if builtins.isPath value || lib.isDerivation value || builtins.isString value then
                  value
                else
                  tomlFormat.generate "strata-theme-${stem}.toml" value;
            in
            assert lib.assertMsg (!(lib.hasInfix "/" stem) && stem != "" && stem != "." && stem != "..") ''
              programs.strata.themes: invalid theme name "${name}" (must be a single filename without "/")
            '';
            ''
              install -Dm644 ${lib.escapeShellArg "${source}"} "$out/"${lib.escapeShellArg "${stem}.toml"}
            ''
          ) themes
        )
      )
    else
      null;

  wrapperArgs =
    lib.optionals hasSettings [
      "--set-default"
      "STRATA_CONFIG"
      settingsFile
    ]
    ++ lib.optionals hasThemes [
      "--set-default"
      "STRATA_THEMES_DIR"
      (toString themesDir)
    ];

  integrationFiles =
    name: strata: files:
    pkgs.runCommand "strata-${name}" { strata = lib.getExe strata; } (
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

  wrapped = pkgs.symlinkJoin {
    name = "${package.pname or "strata"}-wrapped-${package.version or "0"}";
    paths = [ package ];
    nativeBuildInputs = [ pkgs.makeWrapper ];
    postBuild = ''
      rm "$out/bin/strata"
      makeWrapper "${lib.getExe package}" "$out/bin/strata" ${lib.escapeShellArgs wrapperArgs}

      if [ -L "$out/share/applications/io.github.lgse.Strata.desktop" ]; then
        cp --remove-destination "$(readlink -f "$out/share/applications/io.github.lgse.Strata.desktop")" \
          "$out/share/applications/io.github.lgse.Strata.desktop"
        substituteInPlace "$out/share/applications/io.github.lgse.Strata.desktop" \
          --replace-fail "${lib.getExe package}" "$out/bin/strata"
      fi

      if [ -L "$out/share/strata/io.github.lgse.Strata.FileManager1.service" ]; then
        cp --remove-destination "$(readlink -f "$out/share/strata/io.github.lgse.Strata.FileManager1.service")" \
          "$out/share/strata/io.github.lgse.Strata.FileManager1.service"
        substituteInPlace "$out/share/strata/io.github.lgse.Strata.FileManager1.service" \
          --replace-fail "${lib.getExe package}" "$out/bin/strata"
      fi
    '';

    passthru = {
      unwrapped = package;
      runtimeHelpers = package.runtimeHelpers or [ ];
      runtimeLibraries = package.runtimeLibraries or [ ];
      fileChooserPortal = integrationFiles "file-chooser-portal" wrapped [
        {
          source = ../data/portal/strata.portal;
          target = "share/xdg-desktop-portal/portals/strata.portal";
        }
        {
          source = ../data/portal/org.freedesktop.impl.portal.desktop.strata.service.in;
          target = "share/dbus-1/services/org.freedesktop.impl.portal.desktop.strata.service";
        }
      ];
      fileManagerService = integrationFiles "file-manager-service" wrapped [
        {
          source = ../data/io.github.lgse.Strata.FileManager1.service;
          target = "share/dbus-1/services/io.github.lgse.Strata.FileManager1.service";
        }
      ];
    };

    meta = package.meta or { mainProgram = "strata"; };
  };
in
if hasSettings || hasThemes then wrapped else package
