import { expect, test } from 'claude-code/testing'

import { START, bed, footerText, mountBand, render, typed } from '../testkit'
import type { Opts } from '../testkit'

const OPTIONS = { options: { branch_prefix: 'wt/' } }
const REAL = { branches: ['main', 'dev'], remotes: ['origin/dev', 'origin/main'], originHead: 'origin/main', head: 'dev' } satisfies Opts

async function start($: any, on: any, opts: Opts = {}) {
  const b = bed(on, opts)
  await $.session.start(START)
  return b
}

test('the band offers Continue here first and Create worktree after a press', OPTIONS, async ($, on) => {
  await start($, on)
  expect(await render($)).toBe('Continue here ▾')
  expect(await render($, 'toggle')).toBe('Create worktree ▾')
  expect(await render($, 'toggle')).toBe('Continue here ▾')
})

test('the default choice comes from the setting', { options: { worktree_default: 'create' } }, async ($, on) => {
  await start($, on)
  expect(await render($)).toBe('Create worktree ▾')
})

const HIDDEN = [
  ['the session already has turns', { turns: 2 }],
  ['outside a git repository', { repo: null }],
] as const

for (const [name, opts] of HIDDEN) {
  test(`the band is not drawn when ${name}`, OPTIONS, async ($, on) => {
    await start($, on, opts)
    expect(await render($)).toBeUndefined()
  })
}

test('the band is drawn inside a linked worktree and hides while a survey is showing', OPTIONS, async ($, on) => {
  await start($, on, { linked: true })
  const ui = await mountBand($, { hasSurvey: true })
  expect(await ui.find({ key: 'worktree' })).toBeUndefined()
  await ui.unmount()
  expect(await render($)).toBe('Continue here ▾')
})

test('the band goes away once the first prompt was handled', OPTIONS, async ($, on) => {
  await start($, on)
  await render($)
  await typed($, { text: 'one' })
  expect(await render($)).toBeUndefined()
})

test('the Base button shows only while Create worktree is chosen, named by the setting until the list is read', OPTIONS, async ($, on) => {
  await start($, on, REAL)
  const ui = await mountBand($)
  expect(await ui.find({ key: 'base' })).toBeUndefined()
  await ui.press({ key: 'worktree' })
  expect((await ui.find({ key: 'base' }))?.props.label).toBe('default-branch ▾')
  await ui.press({ key: 'base' })
  await ui.press({ key: 'base' })
  expect((await ui.find({ key: 'base' }))?.props.label).toBe('origin/main ▾')
  await ui.press({ key: 'worktree' })
  expect(await ui.find({ key: 'base' })).toBeUndefined()
  await ui.unmount()
})

test('pressing Base again closes the list', OPTIONS, async ($, on) => {
  await start($, on, REAL)
  const ui = await mountBand($)
  await ui.press({ key: 'worktree' })
  await ui.press({ key: 'base' })
  expect(await ui.find({ key: 'base-list' })).toBeDefined()
  await ui.press({ key: 'base' })
  expect(await ui.find({ key: 'base-list' })).toBeUndefined()
  await ui.unmount()
})

test('a git that cannot run does not remove the band and the list falls back to the default alone', OPTIONS, async ($, on) => {
  await start($, on, { ...REAL, gitThrows: 'for-each-ref' })
  const ui = await mountBand($)
  await ui.press({ key: 'worktree' })
  await ui.press({ key: 'base' })
  const list = await ui.find({ key: 'base-list' })
  expect((list?.props.options as { value: string }[]).map(option => option.value)).toEqual(['origin/HEAD', 'HEAD'])
  expect(await ui.find({ key: 'worktree' })).toBeDefined()
  await ui.unmount()
})

test('a pick from the Base list becomes the label and the base of the new worktree', OPTIONS, async ($, on) => {
  const b = await start($, on, REAL)
  const ui = await mountBand($)
  await ui.press({ key: 'worktree' })
  await ui.press({ key: 'base' })

  expect(await ui.find({ key: 'base-list' })).toBeDefined()
  await ui.select({ key: 'base-list', value: 'origin/dev' })
  expect(await ui.find({ key: 'base-list' })).toBeUndefined()
  expect((await ui.find({ key: 'base' }))?.props.label).toBe('origin/dev ▾')
  await ui.unmount()

  await typed($, { text: 'fix login' })
  expect(b.created[0]?.base).toBe('origin/dev')
})

test('switching back to Continue here closes the list', OPTIONS, async ($, on) => {
  await start($, on, REAL)
  const ui = await mountBand($)
  await ui.press({ key: 'worktree' })
  await ui.press({ key: 'base' })
  await ui.press({ key: 'worktree' })
  expect(await ui.find({ key: 'base-list' })).toBeUndefined()
  await ui.unmount()
})

test('a bad project path shows a warning on the band', OPTIONS, async ($, on) => {
  await start($, on, { projectConfig: '{"worktree_path":"/tmp/{name}"}' })
  await render($)
  const ui = await mountBand($)
  expect((await ui.find({ type: 'Text', text: /outside the repository/ }))?.text).toContain('worktree_path')
  await ui.unmount()
})

test('the footer says worktree only while Create is chosen', OPTIONS, async ($, on) => {
  await start($, on)
  await render($)
  expect(await footerText($)).toBe('')
  await render($, 'toggle')
  expect(await footerText($)).toBe('→ worktree')
})

const FOCUS = { component: 'AbovePrompt', requestId: 'band' } as const

// 一覧を開いた帯に、リングが動くイベントを起こして、一覧が残るかを見る
async function afterFocus($: any, on: any, event: Record<string, unknown>) {
  on('ui.focus', () => ({}))
  await start($, on, REAL)
  const ui = await mountBand($)
  await ui.press({ key: 'worktree' })
  await ui.press({ key: 'base' })
  expect(await ui.find({ key: 'base-list' })).toBeDefined()
  await $.ui.focus({ ...FOCUS, ...event })
  const open = (await ui.find({ key: 'base-list' })) !== undefined
  await ui.unmount()
  return open
}

test('the list closes when a person moves the ring to another element', OPTIONS, async ($, on) => {
  expect(await afterFocus($, on, { element: 'worktree', origin: { kind: 'person' } })).toBe(false)
})

test('the list closes when a person moves the ring to an engine stop with no element', OPTIONS, async ($, on) => {
  expect(await afterFocus($, on, { origin: { kind: 'person' } })).toBe(false)
})

for (const element of ['base-list', 'base']) {
  test(`the list stays open when a person moves the ring to ${element}`, OPTIONS, async ($, on) => {
    expect(await afterFocus($, on, { element, origin: { kind: 'person' } })).toBe(true)
  })
}

test('the list stays open when the ring is moved by a plugin', OPTIONS, async ($, on) => {
  expect(await afterFocus($, on, { element: 'worktree', origin: { kind: 'plugin', name: 'wt-launcher' } })).toBe(true)
})

test('a read that failed is tried again when the list is next opened, not when it is closed', OPTIONS, async ($, on) => {
  let reads = 0
  const opts: Opts = { ...REAL, gitThrows: 'for-each-ref', beforeGit: async args => void (args.includes('refs/remotes') && reads++) }
  await start($, on, opts)
  const ui = await mountBand($)
  await ui.press({ key: 'worktree' })
  await ui.press({ key: 'base' })
  await ui.press({ key: 'base' })
  expect(reads).toBe(1)
  opts.gitThrows = undefined
  await ui.press({ key: 'base' })
  expect(reads).toBe(2)
  const labels = ((await ui.find({ key: 'base-list' }))?.props.options as { label: string }[]).map(option => option.label)
  expect(labels[0]).toBe('origin/main')
  await ui.unmount()
})

test('a read that finishes after the band was redrawn from scratch is dropped', OPTIONS, async ($, on) => {
  let redrawn = false
  const opts: Opts = {
    ...REAL,
    // 読み込みの途中でアンケートが出ると帯は消え、戻ったときは新しい帯になる
    beforeGit: async args => {
      if (redrawn || !args.includes('refs/remotes')) return
      redrawn = true
      const survey = await mountBand($, { hasSurvey: true })
      await survey.unmount()
    },
  }
  await start($, on, opts)
  const ui = await mountBand($)
  await ui.press({ key: 'worktree' })
  await ui.press({ key: 'base' })
  await ui.unmount()

  const fresh = await mountBand($)
  expect(await fresh.find({ key: 'base-list' })).toBeUndefined()
  expect((await fresh.find({ key: 'base' }))?.props.label).toBe('default-branch ▾')
  await fresh.unmount()
})
