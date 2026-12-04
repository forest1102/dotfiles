{
  config,
  pkgs,
  lib,
  ...
}:

let
  workspaceSource = import ../../lib/rust-workspace-source.nix { inherit lib; };

  # ルートの workspace の中の 1 つの crate だけをビルド・テストする
  workspaceCrate = crate: {
    pname = crate;
    version = "0.1.0";
    src = workspaceSource { };
    cargoLock.lockFile = ../../Cargo.lock;
    cargoBuildFlags = [
      "-p"
      crate
    ];
  };

  # インストールする agentctl はテストを走らせない（darwin-rebuild のたびにテストのビルドと実行を待たないため）。
  # テストは flake の checks（agentctlTests）で行う。
  agentctl = pkgs.rustPlatform.buildRustPackage (
    workspaceCrate "agentctl"
    // {
      doCheck = false;

      meta.mainProgram = "agentctl";
    }
  );

  # `nix flake check --impure` で走らせる agentctl のテスト
  agentctlTests = pkgs.rustPlatform.buildRustPackage (
    workspaceCrate "agentctl"
    // {
      pname = "agentctl-tests";

      nativeCheckInputs = [ pkgs.git ];

      # Nix のビルドでは、proptest の件数を絞る（既定は 256 件）
      env.PROPTEST_CASES = "24";

      # テストでだけ anodized の #[spec] を検査する（インストールする本体のビルドには入れない）。
      # nixpkgs の cargoCheckHook は `--target` を付け、そのとき RUSTFLAGS が proc-macro（anodized のマクロ）に届かず、検査が外れる。
      # そのため `--target` を付けずに自前で走らせる。
      # agentctl-types は、部品どうしの約束（contract feature）のテストを agentctl と同じ実行で走らせるため、一緒に指定する。
      # 本物の Zellij に当てるテスト（`#[ignore]`）は、サンドボックスにサーバーを起動できないので走らない
      checkPhase = ''
        runHook preCheck
        # 疑似端末の上で動かすテスト（`job_control`）は、疑似端末が開けないときも、飛ばさずに失敗にする
        AGENTCTL_REQUIRE_PTY=1 RUSTFLAGS="--cfg anodized_panic" cargo test --offline -j "$NIX_BUILD_CORES" -p agentctl -p agentctl-types
        runHook postCheck
      '';
    }
  );

  # Zellij プラグイン（WASM）。nixpkgs の wasi32 クロスで wasm32-wasip1 向けにビルドする。
  # WASM はホストで実行できないためテストは cargo test（ネイティブ）側で行い、ここでは無効化する。
  wasmPlugins = {
    workspaces = "zellij-workspaces";
    agents = "agentctl-agents";
  };

  buildWasmPlugin =
    name:
    pkgs.pkgsCross.wasi32.rustPlatform.buildRustPackage (
      workspaceCrate name
      // {
        # nixpkgs の setup hook は clang ラッパーをリンカに設定するが、wasm32-wasip1 では wasm-ld を直接使う。
        # RUSTFLAGS は .cargo/config.toml の linker 設定より優先される
        env.RUSTFLAGS = "-C linker=${pkgs.lld}/bin/wasm-ld -C linker-flavor=wasm-ld";

        doCheck = false;
      }
    );

  # wasm を置く場所は、ここだけで決める（layout の生成、zellij.nix、環境変数が同じものを使う）
  pluginPaths = lib.mapAttrs (
    _: name: "${config.xdg.configHome}/zellij/plugins/${name}.wasm"
  ) wasmPlugins;

  tomlFormat = pkgs.formats.toml { };

  # 既定値と違うものだけを書く（既定値は agentctl が持つ）
  settings = {
    # worktree の置き場所（agentctl の既定値とは違う）。{repo} {repoName} {branch} {name} と先頭の ~ が使える
    worktree.path = "~/.worktrees/{repoName}/{name}";

    # プロジェクトごとに Claude アカウント（CLAUDE_CONFIG_DIR）を切り替える。
    # path はメインのリポジトリのルート。例:
    # {
    #   path = "/Users/isseimoritawork/work/example";
    #   claude_config_dir = "~/.claude-accounts/example";
    # }
    projects = [ ];
  };

  agentctlConfigFile = tomlFormat.generate "agentctl-config.toml" settings;

  # "~" と "~/..." を $HOME 基準のシェル式に変換する
  shellPath =
    p:
    if p == "~" then
      ''"$HOME"''
    else if lib.hasPrefix "~/" p then
      ''"$HOME"/${lib.escapeShellArg (lib.removePrefix "~/" p)}''
    else
      lib.escapeShellArg p;

  accountDirs = lib.unique (map (p: p.claude_config_dir) settings.projects);

  # ~/.claude を元にプロジェクト用アカウントディレクトリを用意する。既存ファイルは上書きしない。
  prepareAccountScript = pkgs.writeText "prepare-claude-account.sh" ''
    prepare_claude_account() {
      local dir base name
      dir="$1"
      base="$HOME/.claude"
      if [ "$dir" = "$base" ]; then
        return 0
      fi
      run mkdir -p "$dir"
      run chmod 700 "$dir"
      for name in CLAUDE.md agents; do
        if [ ! -e "$dir/$name" ] && [ ! -L "$dir/$name" ]; then
          run ln -s "$base/$name" "$dir/$name"
          echo "agentctl: linked $dir/$name -> $base/$name"
        fi
      done
      if [ ! -e "$dir/settings.json" ] && [ ! -L "$dir/settings.json" ] && [ -f "$base/settings.json" ]; then
        run install -m 600 "$base/settings.json" "$dir/settings.json"
        echo "agentctl: seeded $dir/settings.json"
      fi
    }
  '';
in
{
  # zellij.nix が、agentctl とプラグインの場所を共有して使う
  options.agentLauncher = {
    package = lib.mkOption {
      type = lib.types.package;
      readOnly = true;
    };
    plugins = lib.mkOption {
      type = lib.types.attrsOf lib.types.str;
      readOnly = true;
    };
    # Claude のペインのシェル。Claude が終わったら、同じペインがこのシェルになる。zellij.nix の `default_shell` と同じ値にする
    # （保存したセッションの再開で、`set-resurrect-command` のコマンドが `default_shell` と文字列で完全に一致すると、素のシェルのペインになる）
    shell = lib.mkOption {
      type = lib.types.str;
      default = "zsh";
    };
    # flake の checks に出す、テストを走らせる派生物
    checks = lib.mkOption {
      type = lib.types.attrsOf lib.types.package;
      readOnly = true;
    };
  };

  config = {
    agentLauncher = {
      package = agentctl;
      plugins = pluginPaths;
      checks.agentctl = agentctlTests;
    };

    home.packages = [ agentctl ];

    # layout の生成と broker への依頼が使う、プラグインの場所
    home.sessionVariables = {
      AGENTCTL_WORKSPACES_WASM = pluginPaths.workspaces;
      AGENTCTL_AGENTS_WASM = pluginPaths.agents;
      AGENTCTL_SHELL = config.agentLauncher.shell;
    };

    xdg.configFile = lib.mapAttrs' (
      _: name:
      lib.nameValuePair "zellij/plugins/${name}.wasm" {
        source = "${buildWasmPlugin name}/bin/${name}.wasm";
      }
    ) wasmPlugins;

    # config.toml は手で編集するファイルなので、無いときだけ Nix の settings から作る。
    # 以前の Nix ストアへのシンボリックリンクは、普通のファイルに置き換える
    home.activation.seedAgentctlConfig = lib.hm.dag.entryAfter [ "writeBoundary" ] ''
      dest="''${XDG_CONFIG_HOME:-$HOME/.config}/agentctl/config.toml"
      if [ -L "$dest" ] && [[ "$(readlink "$dest")" == /nix/store/* ]]; then
        run rm "$dest"
      fi
      if [ ! -e "$dest" ] && [ ! -L "$dest" ]; then
        run mkdir -p "$(dirname "$dest")"
        run install -m 644 ${agentctlConfigFile} "$dest"
      fi
    '';

    home.activation.prepareClaudeAccounts =
      lib.hm.dag.entryAfter [ "writeBoundary" "seedAiAgentFiles" ]
        ''
          . ${prepareAccountScript}
          ${lib.concatMapStringsSep "\n" (d: "prepare_claude_account ${shellPath d}") accountDirs}
        '';

    programs.zsh.initContent = ''
      # Claude が終わったら、サイドバーに知らせた cwd を取り消す（`SessionEnd` の hook が走らずに死んだときの分）。
      # 外側の Claude の Bash ツールの中の `claude`（目印の環境変数がある）は、外側の知らせを取り消さない。
      # Zellij が固まっていてもシェルを待たせないよう、裏で送って切り離す。終了コードは run-claude のもの
      claude() {
        agentctl run-claude --cwd "$PWD" -- "$@"
        local __status=$?
        # 外側の Claude の Bash ツールの中（同じセッション・ペインの印がある）では、外側の知らせを取り消さない
        if [[ $ZELLIJ_PANE_ID == <-> && "$AGENTCTL_PANE_CWD_HOOKED" != "$ZELLIJ_SESSION_NAME/$ZELLIJ_PANE_ID" ]]; then
          # 裏のジョブの優先度は下げない（nice が許されない環境でも、警告を出さない）
          setopt local_options no_bg_nice
          command zellij pipe --name workspaces-cwd -- "{\"pane\":$ZELLIJ_PANE_ID,\"cwd\":null}" </dev/null >/dev/null 2>&1 &!
        fi
        return $__status
      }

      # Zellij 0.46.0 のクライアントは、セッションを切り替えるたびに signal_listener のスレッドを作り直し、古いスレッドとそのソケット 2 つを閉じない（upstream の不具合）。
      # Ghostty のシェルが受け継ぐ上限（launchd の既定の 256）では、100 回ほど切り替えると "Too many open files" になり、
      # 次の切り替えでセッションの索引が開けずに別名のサーバーを立てようとして、クライアントが panic する。
      # zellij（とそこから立ち上がるサーバー）だけ、開けるファイルの数の上限を上げて起動する。シェル自身の上限は変えない
      __zellij_with_nofile() {
        (
          local __want=10240 __soft __hard
          __soft="$(ulimit -Sn)"
          __hard="$(ulimit -Hn)"
          if [[ "$__hard" != unlimited ]] && (( __hard < __want )); then
            __want=$__hard
          fi
          if [[ "$__soft" != unlimited ]] && (( __soft < __want )); then
            ulimit -Sn "$__want" 2>/dev/null
          fi
          command zellij "$@"
        )
      }

      # 引数なしの zellij は、カレントディレクトリ名のセッション（グループ）に入る（無ければ作る）。
      # Zellij の中ではネストさせない。引数があればそのまま zellij に渡す。
      zellij() {
        if (( $# > 0 )); then
          __zellij_with_nofile "$@"
          return
        fi
        if [[ -n "''${ZELLIJ:-}" ]]; then
          print -u2 "agentctl: already inside Zellij session ''${ZELLIJ_SESSION_NAME:-}"
          return 1
        fi
        local __name="''${PWD:t}"
        __name="''${__name//[^A-Za-z0-9._-]/-}"
        while [[ "$__name" == *--* ]]; do __name="''${__name//--/-}"; done
        __name="''${__name[1,36]}"
        while [[ "$__name" == -* ]]; do __name="''${__name#-}"; done
        while [[ "$__name" == *- ]]; do __name="''${__name%-}"; done
        [[ -z "$__name" ]] && __name=home
        __zellij_with_nofile attach --create "$__name"
      }
    '';
  };
}
