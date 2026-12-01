// 本物の git に contract を当てる（claude plugin test の中では git を動かせないため、テストの外で手元で動かす）。
//   node --experimental-strip-types scripts/git-contract.ts
import { spawnSync } from 'node:child_process'
import { mkdtempSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'

import { GIT_CONTRACT } from '../hooks/git-contract.ts'
import type { MakeGit } from '../hooks/git-contract.ts'

// 署名やユーザー設定に依存しない
const env = { ...process.env, GIT_CONFIG_GLOBAL: '/dev/null', GIT_CONFIG_SYSTEM: '/dev/null', GIT_AUTHOR_NAME: 'n', GIT_AUTHOR_EMAIL: 'n@e', GIT_COMMITTER_NAME: 'n', GIT_COMMITTER_EMAIL: 'n@e' }

function git(cwd: string, ...args: string[]) {
  const result = spawnSync('git', args, { cwd, env, encoding: 'utf8' })
  return { exitCode: result.status ?? 1, stdout: result.stdout, stderr: result.stderr }
}

const roots: string[] = []

const make: MakeGit = fixture => {
  const root = mkdtempSync(join(tmpdir(), 'wt-contract-'))
  roots.push(root)
  const repo = join(root, 'repo')
  git(root, 'init', '-q', '-b', 'main', repo)
  git(repo, 'commit', '-q', '--allow-empty', '-m', 'i')
  // fetch の設定がある remote のブランチから作ると upstream が付く
  if (fixture.remotes.length > 0) git(repo, 'remote', 'add', 'origin', join(root, 'origin.git'))
  for (const branch of fixture.branches.filter(name => name !== 'main')) git(repo, 'branch', branch)
  for (const remote of fixture.remotes) git(repo, 'update-ref', `refs/remotes/${remote}`, 'HEAD')
  if (fixture.originHead !== null) git(repo, 'symbolic-ref', 'refs/remotes/origin/HEAD', `refs/remotes/${fixture.originHead}`)
  if (fixture.head === null) git(repo, 'checkout', '-q', '--detach')
  return { dir: join(root, 'wt'), run: (args, cwd) => git(cwd ?? repo, ...args) }
}

let failed = 0
for (const [name, contract] of Object.entries(GIT_CONTRACT)) {
  try {
    await contract(make)
    console.log(`ok   ${name}`)
  } catch (err) {
    failed++
    console.log(`FAIL ${name}: ${err instanceof Error ? err.message : String(err)}`)
  }
}
for (const root of roots) rmSync(root, { recursive: true, force: true })
console.log(`${Object.keys(GIT_CONTRACT).length - failed} passed, ${failed} failed (git ${git('.', '--version').stdout.trim()})`)
process.exit(failed === 0 ? 0 : 1)
