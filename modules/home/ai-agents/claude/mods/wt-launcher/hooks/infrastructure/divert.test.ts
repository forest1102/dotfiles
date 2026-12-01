// 境界の contract testing。infrastructure が頼る外の振る舞いのうち、git は git-contract.ts に「どの実装も満たすべき」関数として
// 書いてあり、ここでは testkit の FakeGit に当てる（偽物が本物とずれたら落ちる）。同じ関数を本物の git に当てるのは
// scripts/git-contract.ts（claude plugin test の中では node:child_process を import できず、テストの $ には process も model も無いため）。
// 後半は、その偽物の世界を $ 越しに頼む infrastructure（手順の実行・状態の保存・設定の読み込み・後始末の cwd）を、プラグインの送信を通して確かめる
import { expect, test } from 'claude-code/testing'

import { GIT_CONTRACT } from '../git-contract'
import { FakeGit, START, bed, mountBand, render, typed } from '../testkit'
import type { Opts } from '../testkit'

for (const ignoreCase of [false, true]) {
  for (const [name, contract] of Object.entries(GIT_CONTRACT)) {
    test(`FakeGit satisfies the git contract${ignoreCase ? ' (ignoring case)' : ''}: ${name}`, () =>
      contract(fixture => {
        const git = new FakeGit('/r/app', { ...fixture, ignoreCase }, '/r/app')
        return { dir: '/r/wt', run: (args, cwd) => git.run(args, cwd) }
      }))
  }
}

const OPTIONS = { options: { branch_prefix: 'wt/' } }
const WORKTREE = '/r/app/.claude/worktrees/wt-fix-login'

// 描画して create を選んだ状態にする
async function create($: any, on: any, opts: Opts = {}) {
  const b = bed(on, opts)
  await $.session.start(START)
  await render($)
  await render($, 'toggle')
  return b
}

test('a throwing model falls back to a dated name', OPTIONS, async ($, on) => {
  const b = await create($, on, { modelThrows: true })
  await typed($, { text: 'Fix the login form' })
  expect(b.created[0]?.branch).toMatch(/^wt\/\d{8}-fix-the-login-form$/)
})

test('a failed submit shows its reason in red on the band until the choice is switched', OPTIONS, async ($, on) => {
  await create($, on, { failAdd: "'/x' already exists" })
  await typed($, { text: 'fix login' })

  const ui = await mountBand($)
  const shown = await ui.find({ type: 'Text', text: /already exists/ })
  expect(shown?.props.color).toBe('text-danger')
  await ui.press({ key: 'worktree' })
  expect(await ui.find({ type: 'Text', text: /already exists/ })).toBeUndefined()
  await ui.unmount()
})

test('git runs with a fixed locale and only worktree add gets a long timeout', OPTIONS, async ($, on) => {
  const b = await create($, on)
  await typed($, { text: 'fix login' })
  const inits = b.inits as { env?: Record<string, string>; timeoutMs?: number }[]
  expect(inits.every(init => init.env?.LC_ALL === 'C')).toBe(true)
  const timed = b.git.calls.flatMap((call, index) => (inits[index]?.timeoutMs === undefined ? [] : [call.args[0] + ' ' + call.args[1]]))
  expect(timed).toEqual(['worktree add'])
})

test('the project file is read from the main root even inside a linked worktree', OPTIONS, async ($, on) => {
  const b = await create($, on, { linked: true, projectConfig: '{"branch_prefix":"p/"}' })
  await typed($, { text: 'fix login' })
  expect(b.created[0]?.branch).toBe('p/fix/login')
})

const listings = (b: ReturnType<typeof bed>) => b.git.commands.filter(args => args[0] === 'for-each-ref' && args.includes('refs/remotes'))

test('drawing the band reads no bases, and pressing Base reads them once', OPTIONS, async ($, on) => {
  const b = bed(on, { remotes: ['origin/dev'] })
  await $.session.start(START)
  const ui = await mountBand($)
  await ui.press({ key: 'worktree' })
  expect(listings(b)).toHaveLength(0)

  // 押下が重なっても読み込みは 1 回で、押した回数ぶん開閉する
  await Promise.all([ui.press({ key: 'base' }), ui.press({ key: 'base' })])
  await ui.unmount()
  expect(listings(b)).toHaveLength(1)
})

test('a throw from EnterWorktree removes the worktree and the branch that were made', OPTIONS, async ($, on) => {
  const b = await create($, on, { enter: 'throw' })
  const r = await typed($, { text: 'fix login' })
  expect(r.drop).toContain('Could not create the worktree')
  expect(b.removed).toEqual([WORKTREE])
  expect(b.deleted).toEqual(['wt/fix/login'])
  expect(b.created).toEqual([])
})

test('cleanup after a failed enter runs in the main root', OPTIONS, async ($, on) => {
  const b = await create($, on, { enter: 'error', linked: true })
  await typed($, { text: 'fix login' })
  const cleanup = b.git.calls.filter(call => (call.args[0] === 'worktree' && call.args[1] === 'remove') || call.args[0] === 'branch')
  expect(cleanup).toHaveLength(2)
  expect(cleanup.every(call => call.cwd === '/r/app')).toBe(true)
})

test('a redraw while the worktree is being made does not lose the offer when the submit fails', OPTIONS, async ($, on) => {
  // 作成の間は処理済みなので、描画が帯の印を消す。失敗したら送り直せるよう印を戻す
  const b = bed(on, { enter: 'error', during: () => render($) })
  await $.session.start(START)
  await render($)
  await render($, 'toggle')

  expect((await typed($, { text: 'fix login' })).drop).toContain('EnterWorktree')
  expect((await typed($, { text: 'fix login' })).drop).toContain('EnterWorktree')
  expect(b.removed).toHaveLength(2)
})
