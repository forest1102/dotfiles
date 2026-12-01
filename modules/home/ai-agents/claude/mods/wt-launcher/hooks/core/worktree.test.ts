import { expect, test } from 'claude-code/testing'

import { forAll, words } from '../gen'
import { expandPath, uniqueBranch } from './worktree'

const ROOT = '/r/app'
const HOME = '/home/u'

test('name has no slash and values are not expanded again', () => {
  forAll(2, 300, r => words(r), branch => {
    const path = expandPath('{repo}/{name}', { repo: ROOT, branch, home: HOME })
    const name = path.slice(`${ROOT}/`.length)
    expect(name).not.toContain('/')
    expect(name).toBe(branch.replaceAll('/', '-'))
  })
  expect(expandPath('{name}', { repo: ROOT, branch: '{repo}', home: HOME })).toBe(`${ROOT}/{repo}`)
  expect(expandPath('~/wt/{name}', { repo: ROOT, branch: '{repo}', home: HOME })).toBe(`${HOME}/wt/{repo}`)
})

test('a unique branch is never in the existing set', () => {
  forAll(
    4,
    500,
    r => {
      const branch = words(r)
      const existing = new Set<string>()
      for (let i = r.int(0, 5); i > 0; i--) existing.add(r.pick([branch, `${branch}-2`, `${branch}-3`, words(r), `${branch}/x`, branch.split('/')[0]!]))
      return { branch, existing }
    },
    ({ branch, existing }) => {
      const out = uniqueBranch(branch, existing)
      expect(existing.has(out)).toBe(false)
      expect(out.length).toBeGreaterThanOrEqual(branch.length)
      for (const other of existing) {
        expect(out.startsWith(`${other}/`)).toBe(false)
        expect(other.startsWith(`${out}/`)).toBe(false)
      }
    },
  )
  expect(uniqueBranch('fix', new Set())).toBe('fix')
  expect(uniqueBranch('fix', new Set(['fix', 'fix-2']))).toBe('fix-3')
  expect(uniqueBranch('fix/login', new Set(['fix']))).toBe('fix-login')
  expect(uniqueBranch('fix/login', new Set(['fix', 'fix-login']))).toBe('fix-login-2')
  // 大文字小文字だけ違う既存のブランチとも重ならない
  expect(uniqueBranch('fix/login', new Set(['Fix/Login']))).toBe('fix/login-2')
  expect(uniqueBranch('fix/login', new Set(['FIX']))).toBe('FIX-login')
  expect(uniqueBranch('Fix/Login', new Set(['fix/login']))).toBe('Fix/Login-2')
})

