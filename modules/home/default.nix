{ pkgs, ... }:

{
  imports = [
    ./agent-launcher.nix
    ./ai-agents.nix
    ./ghostty.nix
    ./neovim.nix
    ./terminal-browser.nix
    ./zellij.nix
  ];

  home.stateVersion = "26.05";
  home.sessionPath = [
    "$HOME/.local/bin"
  ];
  home.packages = [
    pkgs.google-cloud-sdk
    pkgs.herdr
    pkgs.nodejs
    pkgs.python3
  ];

  programs.home-manager.enable = true;
  programs.mise.enable = true;

  programs.zsh = {
    enable = true;
    # compinit はここだけで呼ぶ（/etc/zshrc 側は modules/darwin で止めている）。
    # - dump は zsh のバージョンごとに分ける。Nix の zsh と /bin/zsh が同じ dump を書き合うと、
    #   切り替わるたびに作り直しになるため
    # - 補完ファイルの権限の監査（compaudit）は重いので、dump が無いか 1 日より古いときだけ行う
    completionInit = ''
      autoload -U compinit
      __zcompdump="''${XDG_CACHE_HOME:-$HOME/.cache}/zsh/zcompdump-$ZSH_VERSION"
      [[ -d "''${__zcompdump:h}" ]] || mkdir -p "''${__zcompdump:h}"
      __zcompdump_stale=( "$__zcompdump"(N.mh+24) )
      if [[ ! -s "$__zcompdump" || ''${#__zcompdump_stale} -gt 0 ]]; then
        compinit -d "$__zcompdump"
        # compinit は中身が変わらないと dump を書き直さないので、監査した時刻を mtime に残す
        touch "$__zcompdump"
      else
        compinit -C -d "$__zcompdump"
      fi
      unset __zcompdump __zcompdump_stale
    '';
    initContent = ''
      if [[ -o interactive ]]; then
        typeset -g __last_dir_file="''${XDG_STATE_HOME:-$HOME/.local/state}/zsh/last-dir"

        __save_last_dir() {
          mkdir -p "''${__last_dir_file:h}"
          print -r -- "$PWD" >| "$__last_dir_file"
        }

        autoload -Uz add-zsh-hook
        add-zsh-hook chpwd __save_last_dir
        add-zsh-hook zshexit __save_last_dir

        if [[ "$PWD" == "$HOME" && -r "$__last_dir_file" ]]; then
          __last_dir="$(<"$__last_dir_file")"
          if [[ -n "$__last_dir" && -d "$__last_dir" ]]; then
            cd "$__last_dir"
          fi
          unset __last_dir
        fi

        __save_last_dir
      fi

      # マシン固有の設定は Git 管理外の ~/.zshrc.local に書く
      if [[ -r "$HOME/.zshrc.local" ]]; then
        source "$HOME/.zshrc.local"
      fi
    '';
  };
}
