import type { Choice, Offered } from '../../types'
import { createWorktree } from './create'
import type { Flow, Plan } from './plan'

export const INITIAL: Flow = { handled: false, choice: null, base: null, notice: null }

export type OfferInput = { turns: number; isHandled: boolean; hasSurvey: boolean; root: string | null }

export type Prompt = { text: string; command?: unknown; isMeta?: true; origin: { kind: string } }

export function shouldOffer(input: OfferInput): input is OfferInput & { root: string } {
  return input.turns === 0 && !input.isHandled && !input.hasSurvey && input.root !== null
}

export function selected(flow: Flow, offered: Offered): Choice {
  return flow.choice ?? offered.settings.worktree_default
}

// 今の選択（null は設定の既定）を入れ替えた結果
export function flipped(choice: Choice | null, offered: Offered): Choice {
  return (choice ?? offered.settings.worktree_default) === 'create' ? 'continue' : 'create'
}

// 送信を止めるときだけ理由を返す。通すとき（Continue、対象外、成功した Create）は null。
// 「処理済み」は作成の前に保存する。作成の待ちの間に来た次の送信が、もう一度作らないようにするため
export function* submit(flow: Flow, offered: Offered | null, prompt: Prompt): Plan<string | null> {
  if (prompt.command || prompt.isMeta || prompt.origin.kind !== 'composer') return null
  if (offered === null || flow.handled) return null

  const picked = selected(flow, offered)
  const started: Flow = { ...flow, handled: true, notice: null }
  yield { op: 'save', flow: started }
  if (picked === 'continue') return null

  const created = yield* createWorktree(offered, prompt.text, flow.base)
  if (created.ok) return null
  yield { op: 'save', flow: { ...started, handled: false, notice: created.reason } }
  return created.reason
}
