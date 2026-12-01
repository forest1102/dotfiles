import { expect, test } from 'claude-code/testing'

import { forAll, text, words } from '../gen'
import { branchFromReply, buildNamePrompt, fallbackBranch } from './naming'

const PREFIXES = ['', 'wt/', 'feat/', 'x-', 'user/jira-']

// ref として使えない形（先頭末尾の記号、`..`、`@{`、`.lock`、空の区間、許可外の文字）
const BAD_REF = /\.\.|@\{|\/\/|\/\.|\.lock(\/|$)|^[-./]|[/.-]$|[^a-z0-9._/-]/

const wrap = (json: string, kind: number) =>
  [json, `\`\`\`json\n${json}\n\`\`\``, `Here you go: ${json} Hope that helps.`][kind] ?? json

test('a generated name always has the prefix and is a usable ref', () => {
  forAll(1, 600, r => ({ prefix: r.pick(PREFIXES), branch: text(r, 40), kind: r.int(0, 2) }), ({ prefix, branch, kind }) => {
    const name = branchFromReply(prefix, wrap(JSON.stringify({ branch }), kind))
    if (name === null) return
    expect(name.startsWith(prefix)).toBe(true)
    expect(name.startsWith('-')).toBe(false)
    expect(name.slice(prefix.length)).not.toBe('')
    expect(name.slice(prefix.length)).not.toMatch(BAD_REF)
  })
})

test('a reply without a usable branch gives null', () => {
  for (const reply of [null, '', 'no json', '{"branch": 5}', '{"branch": "///"}', '{"branch": "..."}', '{"other": "a"}', '[1]']) {
    expect(branchFromReply('wt/', reply)).toBeNull()
  }
  expect(branchFromReply('feat/', '{"branch": "Fix Login Error"}')).toBe('feat/fix-login-error')
})

test('the fallback always has the prefix and is a usable ref', () => {
  forAll(2, 600, r => ({ prefix: r.pick(PREFIXES), message: text(r, 60), at: r.int(0, 2_000_000_000_000) }), ({ prefix, message, at }) => {
    const name = fallbackBranch(prefix, message, new Date(at))
    expect(name.startsWith(prefix)).toBe(true)
    expect(name.startsWith('-')).toBe(false)
    expect(name.slice(prefix.length)).toMatch(/^\d{8}-./)
    expect(name.slice(prefix.length)).not.toMatch(BAD_REF)
  })
})

test('the prompt carries the message and adds instructions only when given', () => {
  forAll(3, 200, r => ({ message: text(r, 40), instructions: r.bool() ? words(r) : '  ' }), ({ message, instructions }) => {
    const prompt = buildNamePrompt(instructions, message)
    expect(prompt.endsWith(instructions.trim() === '' ? message : instructions.trim())).toBe(true)
    expect(prompt.includes('Branch instructions:')).toBe(instructions.trim() !== '')
  })
  expect(buildNamePrompt('', 'x'.repeat(9000)).length).toBeLessThan(9000)
})
