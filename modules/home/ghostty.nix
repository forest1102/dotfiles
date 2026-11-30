{ pkgs, ... }:

{
  programs.ghostty = {
    enable = true;
    package = pkgs.ghostty-bin;

    # GUI エディタに近い読みやすさを狙い、行間・余白・文字の太さを広めにとる
    settings = {
      font-family = "JetBrainsMono Nerd Font";
      font-size = 13.5;
      adjust-cell-height = "35%";
      window-padding-x = 16;
      window-padding-y = 12;
      window-padding-balance = true;
      font-thicken = true;
      minimum-contrast = 1.1;
      # Neovim（背景透過）と herdr も rose-pine に揃えている
      theme = "Rose Pine";
    };
  };
}
