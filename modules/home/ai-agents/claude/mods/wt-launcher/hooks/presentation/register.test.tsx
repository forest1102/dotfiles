import { expect, test } from 'claude-code/testing'

import { START, bed, render, typed } from '../testkit'

const OPTIONS = { options: { branch_prefix: 'wt/' } }

test('a create prompt goes through once and the next prompt is left alone', OPTIONS, async ($, on) => {
  const b = bed(on)
  await $.session.start(START)
  await render($)
  await render($, 'toggle')

  expect((await typed($, { text: 'one' })).drop).toBeUndefined()
  expect((await typed($, { text: 'two' })).drop).toBeUndefined()

  expect(b.created).toHaveLength(1)
  expect(b.reached).toEqual(['one', 'two'])
})

test('a failure outside the plan lets the prompt through instead of blocking it', OPTIONS, async ($, on) => {
  // EnterWorktree の失敗のあとの後始末が例外になると、手順の外へ出る。入力を止めずに通す
  const b = bed(on, { enter: 'error', gitThrows: 'remove' })
  await $.session.start(START)
  await render($)
  await render($, 'toggle')

  const r = await typed($, { text: 'fix login' })

  expect(r.drop).toBeUndefined()
  expect(b.reached).toEqual(['fix login'])
})
