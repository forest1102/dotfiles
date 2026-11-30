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

  # macOS では auto-optimise-store に既知の不具合があるため、launchd で定期実行する。
  # 既定の実行時刻は gc が日曜 3:15、optimise が日曜 4:15。
  nix.gc = {
    automatic = true;
    options = "--delete-older-than 30d";
  };
  nix.optimise.automatic = true;

  # 定期実行の間にディスクが埋まらないよう、ビルド中に空きが 10 GiB を切ったら GC する。
  nix.settings.min-free = 10 * 1024 * 1024 * 1024;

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
  ];

  system.stateVersion = 6;
}
