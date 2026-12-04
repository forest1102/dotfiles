{
  config,
  pkgs,
  lib,
  ...
}:

let
  # Rose Pine (main) の公式パレット
  rgb = r: g: b: {
    _args = [
      r
      g
      b
    ];
  };
  c = {
    base = rgb 25 23 36;
    surface = rgb 31 29 46;
    overlay = rgb 38 35 58;
    highlight_high = rgb 82 79 103;
    muted = rgb 110 106 134;
    text = rgb 224 222 244;
    love = rgb 235 111 146;
    gold = rgb 246 193 119;
    rose = rgb 235 188 186;
    pine = rgb 49 116 143;
    foam = rgb 156 207 216;
    iris = rgb 196 167 231;
  };
  none = {
    _args = [ 0 ];
  };

  style = base: background: e0: e1: e2: e3: {
    inherit base background;
    emphasis_0 = e0;
    emphasis_1 = e1;
    emphasis_2 = e2;
    emphasis_3 = e3;
  };

  textStyle = bg: style c.text bg c.gold c.foam c.pine c.iris;
  ribbon = bg: style c.base bg c.love c.gold c.iris c.foam;

  launcher = config.agentLauncher;
  # KDL のノード名・MessagePlugin の URL は、プラグインの絶対パスから作る
  workspacesUrl = "file:${launcher.plugins.workspaces}";
  agentsUrl = "file:${launcher.plugins.agents}";

  # タブの枠（左に workspaces と agents、下にバー）を含む既定のレイアウトは、agentctl の layout が唯一の作り手
  defaultLayout = pkgs.runCommand "zellij-default-layout.kdl" {
    AGENTCTL_WORKSPACES_WASM = launcher.plugins.workspaces;
    AGENTCTL_AGENTS_WASM = launcher.plugins.agents;
  } "${launcher.package}/bin/agentctl layout --default > $out";

  numberedTabs = lib.concatStringsSep "\n        " (
    lib.genList (
      i:
      let
        n = toString (i + 1);
      in
      ''bind "${n}" { GoToTab ${n}; SwitchToMode "Normal"; }''
    ) 9
  );

  # MessagePlugin は、同じ URL・同じ設定（mode "view"）のすべての view に届く。動くのはアクティブなタブの view だけ
  pluginMessage = url: name: payload: ''
    MessagePlugin "${url}" {
                    name "${name}"
                    payload "${payload}"
                    mode "view"
                }'';
  viewMessage = url: pluginMessage url "keybind";
  # 新しいペイン: agents の view が、フォーカス中のペインの Claude の記録（agentctl の hooks）と cwd から、開き先を決める
  newPaneMessage = pluginMessage agentsUrl "new_pane";
in
{
  programs.zellij = {
    enable = true;

    # Ghostty / Neovim と同じ rose-pine のパレットを、ここで定義して使う
    themes.rose-pine.themes.rose-pine = {
      text_unselected = textStyle c.surface;
      text_selected = textStyle c.overlay;
      ribbon_selected = ribbon c.pine;
      ribbon_unselected = ribbon c.muted;
      table_title = style c.pine none c.gold c.foam c.pine c.iris;
      table_cell_selected = textStyle c.overlay;
      table_cell_unselected = textStyle c.surface;
      list_selected = textStyle c.overlay;
      list_unselected = textStyle c.surface;
      # フォーカス中の枠は foam で目立たせ、そうでない枠は控えめな highlight_high にする。
      # Zellij 0.46 は、フォーカスのない枠の色をペインのタイトルの文字にも使うので、読める濃さが要る（base との対比 2.25）。
      # 積んだペイン（stack）の、フォーカスのないペインのタイトル（`render_stack_list_entry` と `render_stack_list_row_entry`）や余白の行は、この色を半分に薄めて描く。
      # それでも base との対比は 1.44 で、Ghostty の minimum-contrast 1.1 を割らない
      frame_selected = style c.foam none c.gold c.foam c.iris none;
      frame_unselected = style c.highlight_high none c.gold c.foam c.iris none;
      frame_highlight = style c.gold none c.iris c.gold c.gold c.gold;
      exit_code_success = style c.pine none c.foam c.base c.iris c.rose;
      exit_code_error = style c.love none c.gold none none none;
      multiplayer_user_colors = {
        player_1 = c.iris;
        player_2 = c.pine;
        player_3 = none;
        player_4 = c.gold;
        player_5 = c.foam;
        player_6 = none;
        player_7 = c.love;
        player_8 = none;
        player_9 = none;
        player_10 = none;
      };
    };

    settings = {
      theme = "rose-pine";
      # `default` という名前は Zellij 組み込みのレイアウトと同じになり、セッションマネージャーが組み込みの方を選んでしまうため、別の名前にする
      default_layout = "workspace";
      # セッションのレイアウトを保存して、あとから再開できるようにする。Claude のペインは、agentctl が Claude を端末の前面のジョブとして動かし、終わったら自分をシェルに置き換える（`run-claude --then-shell`）。
      # Claude の実行中は、agentctl が `zellij action set-resurrect-command` で「worktree で始まるシェル」として復元させると宣言する（終わったら宣言を消す）。
      # そのため、保存しても Claude の待機ペイン（Enter で素の claude が再実行される）は残らない。
      # 復元のコマンドが `default_shell` と文字列で完全に一致すると素のシェルのペインになるので、値は agentLauncher.shell（agentctl の `AGENTCTL_SHELL`）と同じにする
      session_serialization = true;
      default_shell = config.agentLauncher.shell;
      # 起動時のヒント画面とリリースノートを出さない（キー入力を奪うため）
      show_startup_tips = false;
      show_release_notes = false;
      # ペインの枠の角を丸くする
      ui.pane_frames.rounded_corners = true;
    };
  };

  # extraConfig は KDL をそのまま書ける。ここでは次の 2 つを定義する。
  # 1. load_plugins: セッションに 1 つだけ画面なしで起動する。workspaces の daemon（タブ名の自動付けなど）。
  #    初回はプラグインの権限確認が表示される。プラグイン URL は KDL のノード名で引用符が必要だが、
  #    settings の自動生成では付かないためここに書く。
  # 2. keybinds: herdr と同じ ctrl+b プレフィックス方式。既定のキー（ctrl+p/t/n/o/s/h/g など）は
  #    Neovim や Claude Code が使うため clear-defaults で全て外し、ctrl+b だけを Zellij が受け取る。
  #    ctrl+b を押すと tmux モードに入り、次の 1 キーで操作して通常モードへ戻る。ctrl+b ctrl+b で ctrl+b そのものを送る。
  programs.zellij.extraConfig = ''
    load_plugins {
        "${workspacesUrl}" {
            mode "daemon"
        }
    }

    keybinds clear-defaults=true {
        normal {
            bind "Ctrl b" { SwitchToMode "Tmux"; }
        }
        tmux {
            // プレフィックスの取り消し・ctrl+b そのものの送信
            bind "Esc" "Enter" { SwitchToMode "Normal"; }
            bind "Ctrl b" { Write 2; SwitchToMode "Normal"; }

            // ペイン（herdr: v / minus / x / z / h j k l / shift+h j k l / tab）
            // v / -: Claude が今いる worktree に合わせて開く（プラグイン経由）。V / _: Zellij 既定の開き方（フォーカス中のペインと同じ場所。プラグインが動かないときの逃げ道）
            bind "v" {
                ${newPaneMessage "right"}
                SwitchToMode "Normal"
            }
            bind "-" {
                ${newPaneMessage "down"}
                SwitchToMode "Normal"
            }
            bind "V" { NewPane "Right"; SwitchToMode "Normal"; }
            bind "_" { NewPane "Down"; SwitchToMode "Normal"; }
            bind "x" { CloseFocus; SwitchToMode "Normal"; }
            bind "z" { ToggleFocusFullscreen; SwitchToMode "Normal"; }
            bind "h" "Left" { MoveFocus "Left"; SwitchToMode "Normal"; }
            bind "j" "Down" { MoveFocus "Down"; SwitchToMode "Normal"; }
            bind "k" "Up" { MoveFocus "Up"; SwitchToMode "Normal"; }
            bind "l" "Right" { MoveFocus "Right"; SwitchToMode "Normal"; }
            bind "H" { MovePane "Left"; SwitchToMode "Normal"; }
            bind "J" { MovePane "Down"; SwitchToMode "Normal"; }
            bind "K" { MovePane "Up"; SwitchToMode "Normal"; }
            bind "L" { MovePane "Right"; SwitchToMode "Normal"; }
            bind "Tab" { FocusNextPane; SwitchToMode "Normal"; }
            bind "Shift Tab" { FocusPreviousPane; SwitchToMode "Normal"; }
            bind "P" { SwitchToMode "RenamePane"; PaneNameInput 0; }
            bind "e" { EditScrollback; SwitchToMode "Normal"; }
            bind "r" { SwitchToMode "Resize"; }
            bind "[" { SwitchToMode "Scroll"; }

            // タブ（herdr: c / n / p / 1..9 / shift+t / shift+x）
            bind "c" { NewTab; SwitchToMode "Normal"; }
            bind "n" { GoToNextTab; SwitchToMode "Normal"; }
            bind "p" { GoToPreviousTab; SwitchToMode "Normal"; }
            ${numberedTabs}
            bind "T" { SwitchToMode "RenameTab"; TabNameInput 0; }
            bind "X" { CloseTab; SwitchToMode "Normal"; }

            // ワークスペース（herdr: shift+n / shift+w / shift+d）。Zellij のセッションを「グループ」、タブを「ワークスペース」として扱う
            bind "N" { NewTab; SwitchToMode "Normal"; }
            bind "W" { SwitchToMode "RenameTab"; TabNameInput 0; }
            bind "D" { CloseTab; SwitchToMode "Normal"; }

            // セッション（herdr: q / w / g）。w と g はどちらもセッションマネージャーを開く
            bind "q" { Detach; }
            bind "w" "g" {
                LaunchOrFocusPlugin "session-manager" {
                    floating true
                    move_to_focused_tab true
                }
                SwitchToMode "Normal"
            }

            // サイドバー（herdr: b で開閉）
            // b: 現在のタブのサイドバー（workspaces と agents の両方）を畳む / 戻す
            // s / a: workspaces / agents にフォーカスする（Esc か操作の後に元へ戻る）
            bind "b" {
                ${viewMessage workspacesUrl "collapse"}
                ${viewMessage agentsUrl "collapse"}
                SwitchToMode "Normal"
            }
            bind "s" {
                ${viewMessage workspacesUrl "focus"}
                SwitchToMode "Normal"
            }
            bind "a" {
                ${viewMessage agentsUrl "focus"}
                SwitchToMode "Normal"
            }
            // G: 新しい worktree（workspaces が、ブランチ名を尋ねて今のタブの場所から作る）/ o: 新しいグループ（workspaces が名前を尋ねる）
            bind "G" {
                ${viewMessage workspacesUrl "new_worktree"}
                SwitchToMode "Normal"
            }
            bind "o" {
                ${viewMessage workspacesUrl "new_group"}
                SwitchToMode "Normal"
            }

            // herdr にはない Zellij 固有の操作
            bind "f" { ToggleFloatingPanes; SwitchToMode "Normal"; }
            bind "F" { TogglePaneEmbedOrFloating; SwitchToMode "Normal"; }
            bind "Space" { NextSwapLayout; SwitchToMode "Normal"; }
        }
        resize {
            bind "Esc" "Enter" { SwitchToMode "Normal"; }
            bind "h" "Left" { Resize "Increase Left"; }
            bind "j" "Down" { Resize "Increase Down"; }
            bind "k" "Up" { Resize "Increase Up"; }
            bind "l" "Right" { Resize "Increase Right"; }
            bind "H" { Resize "Decrease Left"; }
            bind "J" { Resize "Decrease Down"; }
            bind "K" { Resize "Decrease Up"; }
            bind "L" { Resize "Decrease Right"; }
            bind "=" "+" { Resize "Increase"; }
            bind "-" { Resize "Decrease"; }
        }
        scroll {
            bind "Esc" "q" "Ctrl c" { ScrollToBottom; SwitchToMode "Normal"; }
            bind "e" { EditScrollback; SwitchToMode "Normal"; }
            bind "/" { SwitchToMode "EnterSearch"; SearchInput 0; }
            bind "j" "Down" { ScrollDown; }
            bind "k" "Up" { ScrollUp; }
            bind "Ctrl f" "PageDown" { PageScrollDown; }
            bind "Ctrl b" "PageUp" { PageScrollUp; }
            bind "d" "Ctrl d" { HalfPageScrollDown; }
            bind "u" "Ctrl u" { HalfPageScrollUp; }
            bind "g" { ScrollToTop; }
            bind "G" { ScrollToBottom; }
        }
        search {
            bind "Esc" "q" "Ctrl c" { ScrollToBottom; SwitchToMode "Normal"; }
            bind "/" { SwitchToMode "EnterSearch"; SearchInput 0; }
            bind "j" "Down" { ScrollDown; }
            bind "k" "Up" { ScrollUp; }
            bind "Ctrl f" "PageDown" { PageScrollDown; }
            bind "Ctrl b" "PageUp" { PageScrollUp; }
            bind "d" "Ctrl d" { HalfPageScrollDown; }
            bind "u" "Ctrl u" { HalfPageScrollUp; }
            bind "n" { Search "down"; }
            bind "N" { Search "up"; }
            bind "c" { SearchToggleOption "CaseSensitivity"; }
            bind "w" { SearchToggleOption "Wrap"; }
            bind "o" { SearchToggleOption "WholeWord"; }
        }
        entersearch {
            bind "Esc" "Ctrl c" { SwitchToMode "Scroll"; }
            bind "Enter" { SwitchToMode "Search"; }
        }
        renametab {
            bind "Esc" "Ctrl c" { UndoRenameTab; SwitchToMode "Normal"; }
            // 確定後に Zellij は未定義の Tab モードへ移るため、Enter で通常モードへ戻す
            bind "Enter" { SwitchToMode "Normal"; }
        }
        renamepane {
            bind "Esc" "Ctrl c" { UndoRenamePane; SwitchToMode "Normal"; }
            bind "Enter" { SwitchToMode "Normal"; }
        }
    }
  '';

  # 初期タブと「+」のタブは、この workspace.kdl の枠（default_tab_template / new_tab_template）になる。
  # `zellij action new-tab --layout <file>`（agentctl launch / workspace）は default_tab_template を使わず、
  # そのファイルだけでタブを作る（agentctl が同じ枠を付けて出力する）。
  xdg.configFile."zellij/layouts/workspace.kdl".source = defaultLayout;
}
