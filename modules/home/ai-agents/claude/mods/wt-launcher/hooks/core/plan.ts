import type { Choice } from '../../types'

// core は `$` を知らない。外に頼みたいことは Op として yield し、答えをそのまま受け取る。
// 手順の判断（何をどの順で行い、失敗したら何を戻すか）をここに閉じ込め、実行は infrastructure が受け持つ
export type GitResult = { exitCode: number; stdout: string; stderr: string }

export type Op =
  | { op: 'git'; args: string[]; cwd?: string; timeoutMs?: number }
  | { op: 'model'; model: string; prompt: string }
  | { op: 'exists'; path: string }
  | { op: 'enter'; path: string }
  | { op: 'context' }

export type Flow = { handled: boolean; choice: Choice | null; base: string | null; notice: string | null }

// save は送信の途中の状態を保存してほしいという頼み
export type Plan<T> = Generator<Op | { op: 'save'; flow: Flow }, T, unknown>

// 各 Op の答え。git: 結果、model: 返信の文字列（答えなし・失敗は null）、exists: 有無、
// enter: 失敗の理由（成功は null）、context: HOME と現在時刻（ミリ秒）
type Reply = {
  git: GitResult
  model: string | null
  exists: boolean
  enter: string | null
  context: { home: string; now: number }
}

export function* ask<K extends keyof Reply>(op: Extract<Op, { op: K }>): Plan<Reply[K]> {
  return (yield op) as Reply[K]
}
