// 状態遷移のテスト。
// 操作の列: render（帯を描く: 最初のプロンプトの前か・アンケートの有無・git の中か）、toggle（Worktree の切り替え）、
//   pickBase（Create のときだけ出る Base の選択）、submit（入力欄・コマンド・メタ・他の 5 種の origin の送信。
//   送信ごとに git add の失敗・EnterWorktree の失敗・存在しない base の選択のどれかが起きうる）。
// 参照モデル: 処理済みか、選択（Worktree と Base）、通知、作った worktree（起点つき）を素の値で持つ。
//   帯が出ていて、まだ処理済みでなく、入力欄の送信のときだけ動く、という言葉どおりに書き、core の関数は使わない。
// 不変条件: 作成は高々 1 回、失敗したら作ったものが残らない、処理済みのあとの送信は git も EnterWorktree も動かさない、
//   core の状態が参照モデルと一致する、Base のボタンは帯が出ていて Create のときだけ出る。
import { expect, test } from 'claude-code/testing'

import { forAll } from '../gen'
import type { Rng } from '../gen'
import { OFFERED, drive, makeWorld } from '../testkit'
import { INITIAL, flipped, selected, shouldOffer, submit } from './flow'
import type { OfferInput } from './flow'

type Op =
  | { op: 'render'; turns: number; hasSurvey: boolean; inRepo: boolean }
  | { op: 'toggle' }
  | { op: 'pickBase'; value: string }
  | { op: 'submit'; origin: (typeof ORIGINS)[number]; command: boolean; meta: boolean; fault: 'none' | 'add' | 'enter' }

const ORIGINS = ['composer', 'task-notification', 'scheduled-trigger', 'peer', 'sdk', 'plugin'] as const

const VALID_BASES = ['HEAD', 'origin/dev', 'main']

function ops(r: Rng): Op[] {
  return Array.from({ length: r.int(1, 14) }, (): Op => {
    const n = r.int(0, 9)
    if (n < 3) return { op: 'render', turns: r.pick([0, 0, 0, 2]), hasSurvey: r.pick([false, false, false, true]), inRepo: r.pick([true, true, true, false]) }
    if (n < 5) return { op: 'toggle' }
    if (n < 6) return { op: 'pickBase', value: r.pick([...VALID_BASES, 'gone']) }
    return { op: 'submit', origin: r.pick(['composer', 'composer', 'composer', ...ORIGINS]), command: r.pick([false, false, false, true]), meta: r.pick([false, false, false, true]), fault: r.pick(['none', 'none', 'add', 'enter']) }
  })
}

type Model = {
  handled: boolean
  choice: 'create' | 'continue' | null
  base: string | null
  notice: boolean
  shown: boolean
  trees: { base: string }[]
}

test('any sequence of renders, toggles, base picks and submits agrees with the reference model', () => {
  forAll(1, 400, ops, sequence => {
    const w = makeWorld({ remotes: ['origin/dev'] })
    let flow = INITIAL
    let offered: typeof OFFERED | null = null
    const model: Model = { handled: false, choice: null, base: null, notice: false, shown: false, trees: [] }

    for (const step of sequence) {
      const callsBefore = w.git.commands.length
      const enteredBefore = w.entered.length
      const branchesBefore = [...w.git.branches]
      const treesBefore = w.git.worktrees.length

      if (step.op === 'render') {
        model.shown = !model.handled && step.turns === 0 && !step.hasSurvey && step.inRepo
        const facts: OfferInput = { turns: step.turns, isHandled: flow.handled, hasSurvey: step.hasSurvey, root: step.inRepo ? '/r/app' : null }
        // 帯の描画が offered を決め直す（出さないと決めたら消す）
        offered = shouldOffer(facts) ? OFFERED : null
      } else if (step.op === 'toggle') {
        if (model.shown) {
          model.choice = (model.choice ?? 'continue') === 'create' ? 'continue' : 'create'
          model.notice = false
          flow = { ...flow, choice: flipped(flow.choice, OFFERED), notice: null }
        }
      } else if (step.op === 'pickBase') {
        // Base のボタンは帯が出ていて Create のときだけある
        if (model.shown && model.choice === 'create') {
          model.base = step.value
          flow = { ...flow, base: step.value }
        }
      } else {
        w.git.failAdd = step.fault === 'add' ? 'rejected' : undefined
        w.enter = step.fault === 'enter' ? 'error' : 'ok'
        w.flow = flow
        const drop = drive(submit(flow, offered, { text: 'fix login', command: step.command ? {} : undefined, ...(step.meta ? { isMeta: true as const } : {}), origin: { kind: step.origin } }), w)
        flow = w.flow

        const acts = model.shown && !model.handled && step.origin === 'composer' && !step.command && !step.meta
        if (!acts) {
          expect(drop).toBeNull()
          expect(w.git.commands.length).toBe(callsBefore)
          expect(w.entered.length).toBe(enteredBefore)
        } else if ((model.choice ?? 'continue') === 'continue') {
          model.handled = true
          model.notice = false
          expect(drop).toBeNull()
        } else {
          const baseExists = model.base === null || VALID_BASES.includes(model.base)
          if (step.fault === 'none' && baseExists) {
            model.handled = true
            model.notice = false
            model.trees.push({ base: model.base === null ? 'origin/HEAD' : model.base === 'HEAD' ? 'sha-main' : model.base })
            expect(drop).toBeNull()
          } else {
            model.notice = true
            expect(drop).not.toBeNull()
            expect(w.git.worktrees.length).toBe(treesBefore)
            expect([...w.git.branches]).toEqual(branchesBefore)
          }
        }
      }

      expect(flow.handled).toBe(model.handled)
      expect(flow.choice).toBe(model.choice)
      expect(flow.base).toBe(model.base)
      expect(flow.notice !== null).toBe(model.notice)
      expect(w.git.worktrees.map(tree => ({ base: tree.base }))).toEqual(model.trees)
      expect(w.git.worktrees.length).toBeLessThanOrEqual(1)
      if (offered !== null) expect(selected(flow, offered)).toBe(model.choice ?? 'continue')
    }
  })
})

test('the choice starts from the setting and flipping alternates it', () => {
  const create = { ...OFFERED, settings: { ...OFFERED.settings, worktree_default: 'create' as const } }
  expect(selected(INITIAL, OFFERED)).toBe('continue')
  expect(selected(INITIAL, create)).toBe('create')
  expect(flipped(null, OFFERED)).toBe('create')
  expect(flipped(null, create)).toBe('continue')
  expect(flipped('create', OFFERED)).toBe('continue')
  expect(flipped('continue', OFFERED)).toBe('create')
})

