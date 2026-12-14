{
  config,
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

  # サイドバーのタブ名の下に出す origin との差（`↑N` / `↓N`）を新しくするため、daemon が origin から fetch する間隔（秒）。
  # リポジトリごとに、この間隔で `git fetch origin` を走らせる（尋ねずに、60 秒で打ち切る）。0 にすると fetch しない
  # （そのときの差は、手で fetch / pull した時点のもの）。
  fetchSecs = 300;

  # KDL のノード名・MessagePlugin の URL は、プラグインの絶対パスから作る
  workspacesUrl = "file:${launcher.plugins.workspaces}";

  # タブの枠（左に幅 32 のサイドバー、下に 1 行のバー）。本体の `inner` は、最初のタブでは `children`、「+」のタブでは `pane`。
  # サイドバーの view の設定（mode "view" だけ）は、キーの MessagePlugin と完全に同じにする。
  # MessagePlugin は、同じ URL・同じ設定のプラグインにだけ届く
  tabFrame = inner: ''
    pane split_direction="vertical" {
        pane size=32 borderless=true {
            plugin location="${workspacesUrl}" {
                mode "view"
            }
        }
        ${inner}
    }
    pane size=1 borderless=true {
        plugin location="${workspacesUrl}" {
            mode "bar"
        }
    }
  '';
  indent8 =
    text:
    lib.concatMapStringsSep "\n" (line: "        ${line}") (lib.splitString "\n" (lib.removeSuffix "\n" text));

  # 初期タブと「+」のタブは、この枠（default_tab_template / new_tab_template）になる。本体は普通のシェルのペイン（Claude は自動で起動しない）。
  # kdl 4（Zellij が使う構文解析）は、子を持つノードの `}` のあとに改行が要る
  workspaceLayout = ''
    layout {
        default_tab_template {
    ${indent8 (tabFrame "children")}
        }
        new_tab_template {
    ${indent8 (tabFrame "pane")}
        }
        tab {
            pane
        }
    }
  '';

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
      # 終わったセッションを保存・復元しない。どのセッションも、いつも今のレイアウトで始まる
      session_serialization = false;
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
            fetch_secs "${toString fetchSecs}"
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

            // ペイン（herdr: v / minus / x / z / h j k l / tab）
            bind "v" { NewPane "Right"; SwitchToMode "Normal"; }
            bind "-" { NewPane "Down"; SwitchToMode "Normal"; }
            bind "x" { CloseFocus; SwitchToMode "Normal"; }
            bind "z" { ToggleFocusFullscreen; SwitchToMode "Normal"; }
            bind "h" "Left" { MoveFocus "Left"; SwitchToMode "Normal"; }
            bind "j" "Down" { MoveFocus "Down"; SwitchToMode "Normal"; }
            bind "k" "Up" { MoveFocus "Up"; SwitchToMode "Normal"; }
            bind "l" "Right" { MoveFocus "Right"; SwitchToMode "Normal"; }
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

            // ワークスペース（herdr: shift+n / shift+w / shift+d）。Zellij のタブを「ワークスペース」として扱い、サイドバーはリポジトリごとにまとめる
            bind "N" { NewTab; SwitchToMode "Normal"; }
            bind "W" { SwitchToMode "RenameTab"; TabNameInput 0; }
            bind "D" { CloseTab; SwitchToMode "Normal"; }

            // セッション（herdr: q / w）。w はセッションマネージャーを開く（サイドバーは今のセッションだけを出す）
            bind "q" { Detach; }
            bind "w" {
                LaunchOrFocusPlugin "session-manager" {
                    floating true
                    move_to_focused_tab true
                }
                SwitchToMode "Normal"
            }

            // サイドバー（herdr: b で開閉）
            // b: サイドバーを畳む / 戻す（全タブ・全セッションに効く）。g: サイドバーにフォーカスする（Esc か操作の後に元へ戻る）
            bind "b" {
                ${viewMessage workspacesUrl "collapse"}
                SwitchToMode "Normal"
            }
            bind "g" {
                ${viewMessage workspacesUrl "focus"}
                SwitchToMode "Normal"
            }
            // G: 新しい worktree（workspaces が、ブランチ名を尋ねて今のタブの場所から作る）
            bind "G" {
                ${viewMessage workspacesUrl "new_worktree"}
                SwitchToMode "Normal"
            }
            // O: 既にある worktree を開く（herdr の open_worktree。今のタブのリポジトリの worktree を一覧から選ぶ）
            bind "O" {
                ${viewMessage workspacesUrl "open_worktree"}
                SwitchToMode "Normal"
            }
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

  xdg.configFile."zellij/layouts/workspace.kdl".text = workspaceLayout;
}
