{
  config,
  pkgs,
  username,
  ...
}:

let
  homeDirectory = "/Users/${username}";
in
{
  users.users.${username} = {
    home = homeDirectory;
  };

  system.primaryUser = username;

  nix.settings.experimental-features = [
    "nix-command"
    "flakes"
  ];

  # launchd で定期実行する。既定の実行時刻は gc が日曜 3:15、optimise が日曜 4:15。
  nix.gc = {
    automatic = true;
    options = "--delete-older-than 30d";
  };
  nix.optimise.automatic = true;

  # store に追加したパスをその場で重複排除する。macOS でストアを壊す不具合は
  # Nix 2.31.3 / 2.32.5 / 2.33 以降で直っており、古い Nix では nix-darwin のアサーションで止まる。
  nix.settings.auto-optimise-store = true;

  # 定期実行の間にディスクが埋まらないよう、ビルド中に空きが 10 GiB を切ったら GC する。
  nix.settings.min-free = 10 * 1024 * 1024 * 1024;

  # compinit は Home Manager の ~/.zshrc だけで呼ぶ。/etc/zshrc でも呼ぶと、起動のたびに補完の初期化が 2 回走る
  programs.zsh.enableGlobalCompInit = false;

  environment.systemPackages = with pkgs; [
    git
    home-manager
  ];

  homebrew = {
    enable = true;
    casks = [ "docker-desktop" ];
  };

  environment.systemPath = [ "${config.homebrew.prefix}/bin" ];

  fonts.packages = with pkgs; [
    nerd-fonts.fira-code
    nerd-fonts.jetbrains-mono
  ];

  system.stateVersion = 6;
}
