import { expect, test } from 'claude-code/testing'

import { DEFAULTS, resolveSettings } from './config'
import { expandPath, isInside } from './worktree'
import { forAll, words } from '../gen'
import type { Settings } from '../../types'

const ROOT = '/r/app'
const HOME = '/home/u'

const VALID: Settings = {
  worktree_path: '{repo}/wt/{name}',
  worktree_base: 'dev',
  worktree_default: 'create',
  branch_prefix: 'feat/',
  branch_instructions: 'be terse',
  generation_model: 'sonnet',
}

const KEYS = Object.keys(DEFAULTS) as (keyof Settings)[]

const NOT_STRINGS = [42, true, null, ['a'], {}]
const BAD_STRINGS: Record<keyof Settings, string[]> = {
  worktree_path: ['', '  ', '{foo}', '{', 'a}b'],
  worktree_base: ['', '-x'],
  worktree_default: ['bogus', 'CREATE', ''],
  branch_prefix: ['-x', '-'],
  branch_instructions: [],
  generation_model: ['', '  '],
}
const junkFor = (key: keyof Settings) => (key === 'branch_instructions' ? NOT_STRINGS : [...NOT_STRINGS, ...BAD_STRINGS[key]])

const project = (value: Record<string, unknown>) => JSON.stringify(value)

test('missing keys take the default', () => {
  expect(resolveSettings({}, null, ROOT, HOME)).toEqual({ settings: DEFAULTS, warnings: [] })
  expect(resolveSettings({}, '{}', ROOT, HOME).settings).toEqual(DEFAULTS)
})

test('a wrong type or unknown value falls to the layer below', () => {
  forAll(1, 300, r => {
    const key = r.pick(KEYS)
    return { key, junk: r.pick(junkFor(key)) }
  }, ({ key, junk }) => {
    expect(resolveSettings({ [key]: junk }, null, ROOT, HOME).settings[key]).toBe(DEFAULTS[key])
    expect(resolveSettings({ [key]: VALID[key] }, project({ [key]: junk }), ROOT, HOME).settings[key]).toBe(VALID[key])
  })
})

test('the project beats the user', () => {
  forAll(2, 100, r => r.pick(KEYS), key => {
    const user = { ...DEFAULTS, ...VALID, [key]: key === 'worktree_default' ? 'continue' : `${VALID[key]}-user` }
    expect(resolveSettings(user, project({ [key]: VALID[key] }), ROOT, HOME).settings[key]).toBe(VALID[key])
    expect(resolveSettings(user, null, ROOT, HOME).settings[key]).toBe(user[key])
  })
})

test('a project file that is not an object is ignored with a warning', () => {
  for (const raw of ['not json', '[1]', 'null', '"x"', '']) {
    const { settings, warnings } = resolveSettings({ branch_prefix: 'u/' }, raw, ROOT, HOME)
    expect(settings.branch_prefix).toBe('u/')
    expect(warnings.length).toBe(1)
  }
})

const TOKENS = [
  '{repo}', '{repoName}', '{branch}', '{name}', '/', '/', 'a', 'wt', '..', '.', '~', '~/', ' ', '-',
  '{constructor}', '{__proto__}', '{toString}', '{foo}', '{', '}', '{{name}}', '$&', '$1',
]

function template(r: Parameters<Parameters<typeof forAll>[2]>[0]): string {
  let out = ''
  for (let i = r.int(1, 8); i > 0; i--) out += r.pick(TOKENS)
  return out
}

test('an accepted template never leaves braces after expansion', () => {
  forAll(1, 500, r => ({ tpl: template(r), branch: words(r) }), ({ tpl, branch }) => {
    const { settings } = resolveSettings({ worktree_path: tpl }, null, ROOT, HOME)
    const path = expandPath(settings.worktree_path, { repo: ROOT, branch, home: HOME })
    expect(path).not.toMatch(/[{}]/)
    expect(path.startsWith('/')).toBe(true)
  })
})

test('a project path that leaves the repository is never used', () => {
  forAll(3, 600, r => template(r), tpl => {
    const { settings } = resolveSettings({}, JSON.stringify({ worktree_path: tpl }), ROOT, HOME)
    expect(isInside(ROOT, expandPath(settings.worktree_path, { repo: ROOT, branch: 'b', home: HOME }))).toBe(true)
  })
  for (const escape of ['../x/{name}', '/tmp/{name}', '~/wt/{name}', '{repo}/../{name}', '{repo}/a/../../{name}', '{repo}']) {
    const { settings, warnings } = resolveSettings({}, JSON.stringify({ worktree_path: escape }), ROOT, HOME)
    expect(settings.worktree_path).toBe('{repo}/.claude/worktrees/{name}')
    expect(warnings.length).toBe(1)
  }
  const kept = resolveSettings({}, JSON.stringify({ worktree_path: '.wt/{name}' }), ROOT, HOME)
  expect(kept.settings.worktree_path).toBe('.wt/{name}')
  expect(kept.warnings).toEqual([])
})

test('the user layer may point outside the repository', () => {
  const { settings } = resolveSettings({ worktree_path: '~/wt/{repoName}/{name}' }, null, ROOT, HOME)
  expect(expandPath(settings.worktree_path, { repo: ROOT, branch: 'a/b', home: HOME })).toBe(`${HOME}/wt/app/a-b`)
})

