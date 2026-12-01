{ pkgs, ... }:

let
  nvw = pkgs.rustPlatform.buildRustPackage {
    pname = "nvw";
    version = "0.1.0";

    # flake が path: で評価されても target/ のビルド成果物をストアにコピーしないよう除く。
    src = pkgs.lib.fileset.toSource {
      root = ../../packages/nvw;
      fileset = pkgs.lib.fileset.difference ../../packages/nvw (
        pkgs.lib.fileset.maybeMissing ../../packages/nvw/target
      );
    };
    cargoLock.lockFile = ../../packages/nvw/Cargo.lock;

    nativeBuildInputs = [
      pkgs.git
      pkgs.makeWrapper
    ];
    nativeCheckInputs = [
      pkgs.git
    ];

    postInstall = ''
      wrapProgram "$out/bin/nvw" \
        --prefix PATH : ${
          pkgs.lib.makeBinPath [
            pkgs.bash
            pkgs.git
            pkgs.neovim
          ]
        }
      cat > "$out/bin/nvw-rplugin" <<EOF
      #!${pkgs.bash}/bin/bash
      export NVW_RPLUGIN=1
      exec "$out/bin/nvw" "\$@"
      EOF
      chmod +x "$out/bin/nvw-rplugin"
    '';
  };
  nvwPluginSource = pkgs.runCommand "nvw-neovim-plugin-source" { } ''
    mkdir -p "$out/plugin"
    cat > "$out/plugin/nvw.vim" <<'EOF'
    if exists('g:loaded_nvw_rplugin')
      finish
    endif
    let g:loaded_nvw_rplugin = 1

    let s:nvw_rplugin = '${nvw}/bin/nvw-rplugin'

    function! s:NvwRequire(host_info) abort
      return jobstart([s:nvw_rplugin], {'rpc': v:true})
    endfunction

    call remote#host#Register('nvw', '*', function('s:NvwRequire'))
    call remote#host#RegisterPlugin('nvw', s:nvw_rplugin, [
          \ {'type': 'function', 'name': 'NvwEnsure', 'sync': 1, 'opts': {}},
          \ ])
    EOF
  '';
  nvwNeovimPlugin = pkgs.vimUtils.buildVimPlugin {
    pname = "nvw-rplugin";
    version = "0.1.0";
    src = nvwPluginSource;
  };
  nvimGitChanges = pkgs.rustPlatform.buildRustPackage {
    pname = "nvim-git-changes";
    version = "0.1.0";

    src = (import ../../lib/rust-workspace-source.nix { lib = pkgs.lib; }) { };
    buildAndTestSubdir = "packages/nvim-git-changes";
    cargoLock.lockFile = ../../Cargo.lock;

    nativeBuildInputs = [
      pkgs.makeWrapper
    ];

    preCheck = ''
      export PATH=${pkgs.lib.makeBinPath [ pkgs.git ]}:$PATH
    '';

    postInstall = ''
      wrapProgram "$out/bin/nvim-git-changes-rplugin" \
        --prefix PATH : ${
          pkgs.lib.makeBinPath [
            pkgs.git
          ]
        }
    '';
  };
  nvimGitChangesPluginSource = pkgs.runCommand "nvim-git-changes-neovim-plugin-source" { } ''
    mkdir -p "$out/plugin"
    cat > "$out/plugin/nvim-git-changes.vim" <<'EOF'
    if exists('g:loaded_nvim_git_changes_rplugin')
      finish
    endif
    let g:loaded_nvim_git_changes_rplugin = 1

    let s:nvim_git_changes_rplugin = '${nvimGitChanges}/bin/nvim-git-changes-rplugin'

    function! s:NvimGitChangesRequire(host_info) abort
      return jobstart([s:nvim_git_changes_rplugin], {'rpc': v:true})
    endfunction

    call remote#host#Register('nvim_git_changes', '*', function('s:NvimGitChangesRequire'))
    call remote#host#RegisterPlugin('nvim_git_changes', s:nvim_git_changes_rplugin, [
          \ {'type': 'function', 'name': 'NvimGitChangesList', 'sync': 0, 'opts': {}},
          \ {'type': 'function', 'name': 'NvimGitChangesHead', 'sync': 0, 'opts': {}},
          \ ])
    EOF
  '';
  nvimGitChangesNeovimPlugin = pkgs.vimUtils.buildVimPlugin {
    pname = "nvim-git-changes-rplugin";
    version = "0.1.0";
    src = nvimGitChangesPluginSource;
  };
  leaf = pkgs.rustPlatform.buildRustPackage {
    pname = "leaf";
    version = "1.28.2";

    src = pkgs.fetchFromGitHub {
      owner = "RivoLink";
      repo = "leaf";
      tag = "1.28.2";
      hash = "sha256-WX9C4gWNPCHWFsHN4xFmShv6dJyYAVgr9xMw5JtoFHI=";
    };
    cargoHash = "sha256-T6GH+Y9zBzSOp54shKtboydIZGPSsSKjuexQ3pQ1FqY=";
  };
  mermaidCli = pkgs.mermaid-cli.overrideAttrs (old: {
    makeWrapperArgs =
      (old.makeWrapperArgs or [ ])
      ++ pkgs.lib.optionals pkgs.stdenv.hostPlatform.isDarwin [
        ''--set-default PUPPETEER_EXECUTABLE_PATH "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"''
      ];
  });
in
{
  xdg.configFile."nvim/lua/dotfiles".source = ./neovim/lua/dotfiles;

  home.packages =
    (with pkgs; [
      bash-language-server
      bat
      claude-code
      codex
      eslint_d
      fd
      fzf
      gh
      git
      imagemagick
      lazygit
      lua-language-server
      marksman
      nixd
      nixfmt
      prettierd
      prisma
      prisma-engines
      ripgrep
      shellcheck
      shfmt
      stylua
      tailwindcss-language-server
      terraform
      typescript-language-server
      vscode-langservers-extracted
    ])
    ++ [
      nvw
      mermaidCli
      leaf
    ];

  programs.neovim = {
    enable = true;
    defaultEditor = true;
    viAlias = true;

    plugins = with pkgs.vimPlugins; [
      blink-cmp
      claudecode-nvim
      conform-nvim
      gitsigns-nvim
      lualine-nvim
      nvim-web-devicons
      render-markdown-nvim
      rose-pine
      snacks-nvim
      todo-comments-nvim
      trouble-nvim
      which-key-nvim
      nvim-lspconfig
      nvimGitChangesNeovimPlugin
      nvwNeovimPlugin
      (nvim-treesitter.withPlugins (
        parsers: with parsers; [
          bash
          css
          html
          javascript
          json
          lua
          markdown
          markdown_inline
          nix
          toml
          tsx
          typescript
          vim
          vimdoc
          yaml
        ]
      ))
    ];

    initLua = builtins.readFile ./neovim/init.lua;
  };
}
