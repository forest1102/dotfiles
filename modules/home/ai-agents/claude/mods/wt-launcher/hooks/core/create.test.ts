// 作成の手順（core の generator）を偽の世界で最後まで動かして確かめる。
// 世界の変わり方は FakeGit が本物の git の記録どおりに返す（infrastructure/divert.test.ts の contract が保証）
import { expect, test } from 'claude-code/testing'

import { forAll } from '../gen'
import { OFFERED, drive, makeWorld } from '../testkit'
import type { Opts } from '../testkit'
import { createWorktree } from './create'

const WORKTREE = '/r/app/.claude/worktrees/wt-fix-login'

const create = (opts: Opts = {}, chosen: string | null = null, message = 'fix login') => {
  const w = makeWorld(opts)
  return { w, result: drive(createWorktree(OFFERED, message, chosen), w) }
}

test('create adds the worktree from the default base and enters it', () => {
  const { w, result } = create()
  expect(result).toEqual({ ok: true, branch: 'wt/fix/login', path: WORKTREE })
  expect(w.git.worktrees).toEqual([{ branch: 'wt/fix/login', path: WORKTREE, base: 'origin/HEAD' }])
  expect(w.git.commands).toContainEqual(['worktree', 'add', '--no-track', '-b', 'wt/fix/login', '--', WORKTREE, 'origin/HEAD'])
  expect(w.entered).toEqual([WORKTREE])
})

test('a taken branch name gets a suffix', () => {
  expect(create({ branches: ['main', 'wt/fix/login'] }).result).toMatchObject({ branch: 'wt/fix/login-2' })
})

test('a failed generation falls back to a dated name with the prefix', () => {
  const { result } = create({ modelThrows: true }, null, 'Fix the login form')
  expect(result.ok && result.branch).toMatch(/^wt\/\d{8}-fix-the-login-form$/)
})

test('a prefix git rejects fails without creating anything', () => {
  const w = makeWorld()
  const result = drive(createWorktree({ ...OFFERED, settings: { ...OFFERED.settings, branch_prefix: 'my prefix/' } }, 'fix', null), w)
  expect(result).toMatchObject({ ok: false, reason: expect.stringContaining('branch_prefix') })
  expect(w.git.worktrees).toEqual([])
})

test('the base is the first default candidate that resolves', () => {
  expect(create({ refs: ['master'], branches: ['master'] }).w.git.worktrees[0]?.base).toBe('master')
})

test('a chosen base replaces the setting and is the only candidate tried', () => {
  const { w } = create({ remotes: ['origin/dev'] }, 'origin/dev')
  expect(w.git.worktrees[0]?.base).toBe('origin/dev')

  const gone = create({}, 'origin/gone')
  expect(gone.result).toMatchObject({ ok: false, reason: expect.stringContaining('origin/gone') })
  expect(gone.w.git.worktrees).toEqual([])
  expect(gone.w.entered).toEqual([])
})

test('HEAD as the base is the HEAD of the worktree the session is in', () => {
  expect(create({ linked: true }, 'HEAD').w.git.worktrees[0]?.base).toBe('sha-linked')
  expect(create({}, 'HEAD').w.git.worktrees[0]?.base).toBe('sha-main')
})

test('a path that already exists fails before git changes anything', () => {
  const { w, result } = create({ paths: [WORKTREE] })
  expect(result).toMatchObject({ ok: false, reason: expect.stringContaining('already exists') })
  expect(w.git.commands.some(args => args[0] === 'worktree')).toBe(false)
})

for (const enter of ['error', 'deny'] as const) {
  test(`a failed EnterWorktree (${enter}) removes the worktree and the branch that were made`, () => {
    const { w, result } = create({ enter })
    expect(result).toMatchObject({ ok: false, reason: expect.stringContaining('EnterWorktree') })
    expect(w.git.removed).toEqual([WORKTREE])
    expect(w.git.deleted).toEqual(['wt/fix/login'])
    expect(w.git.worktrees).toEqual([])
    expect(w.git.branches.has('wt/fix/login')).toBe(false)
  })
}

test('a branch git left behind when add failed is deleted, and the other side of the path is not touched', () => {
  const { w, result } = create({ gitTakenPaths: [WORKTREE] })
  expect(result).toMatchObject({ ok: false, reason: expect.stringContaining('already exists') })
  expect(w.git.branches.has('wt/fix/login')).toBe(false)
  expect(w.git.deleted).toEqual(['wt/fix/login'])
  expect(w.git.removed).toEqual([])
})

test('a branch that differs from an existing one only in case is not chosen', () => {
  const { w, result } = create({ branches: ['main', 'Wt/Fix/Login'], ignoreCase: true })
  expect(result).toMatchObject({ ok: true, branch: 'wt/fix/login-2' })
  expect(w.git.branches.has('Wt/Fix/Login')).toBe(true)
})

test('git is asked whether the name is taken, so a branch missing from the listing is not chosen either', () => {
  const { result } = create({ branches: ['main', 'wt/fix/login'], unlistedBranches: ['wt/fix/login'] })
  expect(result).toMatchObject({ ok: true, branch: 'wt/fix/login-2' })
})

test('a branch another user made after the check is refused and left alone', () => {
  const { w, result } = create({ racedBranches: ['wt/fix/login'] })
  expect(result).toMatchObject({ ok: false, reason: expect.stringContaining('already exists') })
  expect(w.git.branches.has('wt/fix/login')).toBe(true)
  expect(w.git.deleted).toEqual([])
})

test('a failure reason runs from the last fatal or error line to the end', () => {
  const { result } = create({ failAdd: 'first\nerror: second\nhint: third' })
  expect(result).toEqual({ ok: false, reason: 'Could not create the worktree: error: second hint: third' })
})

test('a failed cleanup is reported with what to remove by hand', () => {
  const w = makeWorld({ enter: 'error' })
  const run = w.git.run.bind(w.git)
  w.git.run = (args, cwd) => (args[0] === 'branch' ? { exitCode: 1, stdout: '', stderr: 'error' } : run(args, cwd))
  const result = drive(createWorktree(OFFERED, 'fix login', null), w)
  expect(result).toMatchObject({ ok: false, reason: expect.stringContaining('cleanup failed') })
})

// 失敗のどの時点でも、成功のときだけ作ったものが残る
test('a failure leaves nothing behind and a success leaves exactly one worktree', () => {
  forAll(
    1,
    300,
    r => ({
      enter: r.pick(['ok', 'ok', 'error', 'deny', 'throw'] as const),
      failAdd: r.bool() ? 'rejected' : undefined,
      gitTakenPaths: r.pick([[], [], [WORKTREE]]),
      ignoreCase: r.bool(),
      racedBranches: r.pick([[], [], ['wt/fix/login'], ['Wt/Fix/Login']]),
      refs: r.pick([undefined, [], ['master']]),
      modelThrows: r.bool(),
      branches: r.pick([['main'], ['main', 'wt/fix/login'], ['main', 'wt'], ['main', 'Wt/Fix/Login']]),
      chosen: r.pick([null, null, 'HEAD', 'origin/dev', 'missing']),
    }),
    ({ chosen, ...opts }) => {
      const before = makeWorld({ ...opts, remotes: ['origin/dev'] })
      const w = makeWorld({ ...opts, remotes: ['origin/dev'] })
      const result = drive(createWorktree(OFFERED, 'fix login', chosen), w)
      if (result.ok) {
        expect(w.git.worktrees.map(tree => tree.branch)).toEqual([result.branch])
        expect(w.entered).toEqual([result.path])
      } else {
        expect(w.git.worktrees).toEqual([])
        // 他者が作った分は残る。それ以外は元のまま
        const others = (names: Iterable<string>) => [...names].filter(name => !(opts.racedBranches ?? []).includes(name)).sort()
        expect(others(w.git.branches)).toEqual(others(before.git.branches))
        expect(result.reason.length).toBeLessThanOrEqual(300)
      }
    },
  )
})
