import { expect, test } from 'claude-code/testing'

import { forAll } from '../gen'
import { drive, makeWorld } from '../testkit'
import { GROUP_LIMIT, buildBases, readBases } from './bases'
import type { Refs } from './bases'

const POOL = ['main', 'master', 'dev', 'fix/a', 'x', 'HEAD', 'wt/b']

function refs(r: Parameters<Parameters<typeof forAll>[2]>[0]): Refs {
  const pick = (prefix: string) => Array.from({ length: r.int(0, 25) }, () => `${prefix}${r.pick(POOL)}${r.int(0, 30)}`)
  const locals = [...new Set(pick(''))]
  const remotes = [...new Set([...pick('origin/'), ...pick('up/')])]
  return { locals, remotes, originHead: r.bool() ? (remotes[0] ?? null) : null }
}

test('the default base comes first, with no duplicates and no remote HEAD among the rest', () => {
  forAll(1, 400, r => ({ refs: refs(r), setting: r.pick(['default-branch', 'head', 'release/1', 'main']), head: r.pick(['', 'main', 'abc1234']) }), ({ refs: all, setting, head }) => {
    const { initial, options } = buildBases(setting, all, head)
    const values = options.map(option => option.value)
    expect(values[0]).toBe(initial)
    expect(new Set(values).size).toBe(values.length)
    // 既定が見つからないときだけ、設定の起点 origin/HEAD が先頭に残る
    expect(values.slice(1).some(value => value.endsWith('/HEAD'))).toBe(false)
  })
})

test('local branches come before remote tracking branches', () => {
  forAll(2, 400, r => refs(r), all => {
    const values = buildBases('head', all, 'main').options.map(option => option.value)
    const lastLocal = Math.max(...all.locals.map(name => values.lastIndexOf(name)))
    const firstRemote = Math.min(...all.remotes.map(name => values.indexOf(name)).filter(index => index >= 0))
    if (Number.isFinite(firstRemote) && lastLocal >= 0) expect(lastLocal).toBeLessThan(firstRemote)
  })
})

test('each group is cut to the most recent entries', () => {
  const many = Array.from({ length: GROUP_LIMIT + 10 }, (_, n) => `b${n}`)
  const values = buildBases('head', { locals: many, remotes: many.map(name => `origin/${name}`), originHead: null }, 'main').options.map(option => option.value)
  expect(values).toEqual(['HEAD', ...many.slice(0, GROUP_LIMIT), ...many.slice(0, GROUP_LIMIT).map(name => `origin/${name}`)])
})

test('the default branch setting becomes the real name behind origin/HEAD', () => {
  const real: Refs = { locals: ['dev', 'main'], remotes: ['origin/dev', 'origin/main'], originHead: 'origin/main' }
  expect(buildBases('default-branch', real, 'dev')).toEqual({
    initial: 'origin/main',
    options: [
      { value: 'origin/main', label: 'origin/main' },
      { value: 'HEAD', label: 'HEAD (dev)' },
      { value: 'dev', label: 'dev' },
      { value: 'main', label: 'main' },
      { value: 'origin/dev', label: 'origin/dev' },
    ],
  })
  expect(buildBases('default-branch', { ...real, originHead: null }, 'dev').initial).toBe('main')
  expect(buildBases('default-branch', { locals: ['x'], remotes: [], originHead: null }, 'x').initial).toBe('origin/HEAD')
  expect(buildBases('head', real, 'dev').initial).toBe('HEAD')
  expect(buildBases('release/1.2', real, 'dev').initial).toBe('release/1.2')
})

test('reading the bases labels HEAD with the branch, or the short commit when detached', () => {
  const fixture = { branches: ['main', 'dev'], remotes: ['origin/main'], originHead: 'origin/main' }
  const onBranch = drive(readBases('default-branch'), makeWorld({ ...fixture, head: 'dev' }))!
  expect(onBranch.initial).toBe('origin/main')
  expect(onBranch.options.map(option => option.label)).toEqual(['origin/main', 'HEAD (dev)', 'main', 'dev'])

  const detached = drive(readBases('head'), makeWorld({ ...fixture, head: null }))!
  expect(detached.options[0]).toEqual({ value: 'HEAD', label: 'HEAD (abc1234)' })
})

test('bases that cannot be read are reported as null, and the fallback is the setting alone', () => {
  expect(drive(readBases('develop'), makeWorld({ repo: null }))).toBeNull()
  expect(buildBases('develop', { locals: [], remotes: [], originHead: null }, '')).toEqual({
    initial: 'develop',
    options: [{ value: 'develop', label: 'develop' }, { value: 'HEAD', label: 'HEAD' }],
  })
})
