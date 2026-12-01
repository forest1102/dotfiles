import { atom, read, update } from 'claude-code'
import type { EngineInterface, PluginOptions } from 'claude-code'

import type { BaseChoices, Choice, Offered } from '../../types'
import { buildBases, readBases } from '../core/bases'
import { resolveSettings } from '../core/config'
import { NAMING_TIMEOUT_MS } from '../core/naming'
import { submit } from '../core/flow'
import type { Prompt } from '../core/flow'
import type { Flow, Op, Plan } from '../core/plan'

// 状態の宣言は、読み書きするファイルごとに必要（検証が同じファイルの const だけを読む）
const handled = atom({ plugin: 'wt-launcher', key: 'handled' } as const, false)
const choice = atom({ plugin: 'wt-launcher', key: 'choice' } as const, null as Choice | null)
const base = atom({ plugin: 'wt-launcher', key: 'base' } as const, null as string | null)
const baseOpen = atom({ plugin: 'wt-launcher', key: 'baseOpen' } as const, false)
const notice = atom({ plugin: 'wt-launcher', key: 'notice' } as const, null as string | null)

// linked worktree の中でも main のルートを返す
export async function inspectRepo($: EngineInterface): Promise<string | null> {
  try {
    return (await $.session.repo())?.root ?? null
  } catch {
    return null
  }
}

export async function loadSettings($: EngineInterface, options: PluginOptions, root: string): Promise<Offered> {
  const [home, project] = await Promise.all([$.env.get('HOME'), $.fs.read(`${root}/.claude/wt-launcher.json`).catch(() => null)])
  return { root, ...resolveSettings(options, project, root, home ?? '') }
}

// 描画から呼ばない（git が起動できない・時間切れでも帯を消さないため）。
// 読めなければ既定だけの一覧と ok: false を返す（呼び出し側が次の機会に読み直せる）
export async function loadBases($: EngineInterface, setting: string): Promise<{ choices: BaseChoices; ok: boolean }> {
  try {
    const read = await run($, readBases(setting))
    if (read !== null) return { choices: read, ok: true }
  } catch {
    // 下の既定だけの一覧にする
  }
  return { choices: buildBases(setting, { locals: [], remotes: [], originHead: null }, ''), ok: false }
}

// run の例外の扱い（失敗を generator へ投げ返す）と、Op ごとの実行を分けておく
async function interpret($: EngineInterface, step: Op | { op: 'save'; flow: Flow }): Promise<unknown> {
  switch (step.op) {
    case 'git': {
      // cwd を渡さない git は、セッションのいる worktree で走る。HEAD を起点にするとき、linked の中ではそこの HEAD になる
      // LC_ALL=C: 失敗の判定（a branch named … already exists）と理由を、ロケールに依らず英語の出力に固定する
      const init = { env: { LC_ALL: 'C' }, ...(step.cwd === undefined ? {} : { cwd: step.cwd }), ...(step.timeoutMs === undefined ? {} : { timeoutMs: step.timeoutMs }) }
      const { exitCode, stdout, stderr } = await $.process.run(['git', ...step.args], init)
      return { exitCode, stdout, stderr }
    }
    case 'model': {
      try {
        const answer = await $.model.complete({ model: step.model, prompt: step.prompt, effort: 'low', timeoutMs: NAMING_TIMEOUT_MS, maxTokens: 200 })
        return answer.isAnswered ? answer.text : null
      } catch {
        return null
      }
    }
    case 'exists':
      return $.fs.exists(step.path)
    case 'enter': {
      const entered = await $.tool.call({ tool: 'EnterWorktree', path: step.path })
      return entered.deny !== undefined || entered.isError ? (entered.deny ?? entered.text ?? 'unknown error') : null
    }
    case 'context': {
      const [home, now] = await Promise.all([$.env.get('HOME'), $.clock.now()])
      return { home: home ?? '', now }
    }
    case 'save':
      await update($, handled, () => step.flow.handled)
      await update($, choice, () => step.flow.choice)
      await update($, base, () => step.flow.base)
      // 送信したら一覧は閉じる
      await update($, baseOpen, () => false)
      await update($, notice, () => step.flow.notice)
      return undefined
  }
}

// 手順は core の generator が決める。ここは頼まれたことを $ で行って答えを返すだけ。
// 失敗は generator の中へ投げ返し、戻す処理を core に任せる
async function run<T>($: EngineInterface, plan: Plan<T>): Promise<T> {
  let step = plan.next()
  while (!step.done) {
    let reply: unknown
    try {
      reply = await interpret($, step.value)
    } catch (err) {
      step = plan.throw(err)
      continue
    }
    step = plan.next(reply)
  }
  return step.value
}

// 送信を止めるときだけ { drop } を返す
export async function divert($: EngineInterface, prompt: Prompt, memo: { offered: Offered | null }): Promise<{ drop: string } | null> {
  const current = memo.offered
  const flow: Flow = { handled: await read($, handled), choice: await read($, choice), base: await read($, base), notice: await read($, notice) }
  const reason = await run($, submit(flow, current, prompt))
  if (reason === null) return null
  // 処理済みの間に描画が印を消すので、帯を出し直せるよう戻す
  memo.offered = current
  return { drop: reason }
}
