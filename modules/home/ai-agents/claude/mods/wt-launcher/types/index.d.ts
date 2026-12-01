export type Choice = 'create' | 'continue'

export type Settings = {
  worktree_path: string
  worktree_base: string
  worktree_default: Choice
  branch_prefix: string
  branch_instructions: string
  generation_model: string
}

// value は git に渡す ref、label は一覧に出す文字
export type BaseOption = { value: string; label: string }

// initial は選ばなかったときの起点、options は一覧の並び（先頭が initial）
export type BaseChoices = { initial: string; options: BaseOption[] }

// band を出すと決めた時点の、リポジトリの root と、その時の設定。描画の中では状態を書けないので、モジュールの変数に持つ
export type Offered = { root: string; settings: Settings; warnings: string[] }

declare module 'claude-code' {
  interface PluginState {
    'wt-launcher': {
      handled: boolean
      choice: Choice | null
      base: string | null
      baseOpen: boolean
      notice: string | null
    }
  }
}
