// git の contract: infrastructure が頼る git の振る舞い（終了コード・出力の形・失敗しても残るもの）を、
// 「どの実装も満たすべき」関数として 1 か所に書く。外の import を持たないので、
// テスト（FakeGit に当てる）からも scripts/git-contract.ts（本物の一時リポジトリに当てる）からも同じものを呼べる。
// 期待値は本物の git（2.x）で動かして記録した
import type { GitResult } from './core/plan'

// ignoreCase は、大文字小文字だけ違うブランチを同じものとして扱う実装（macOS の既定のファイルシステム）を指す。本物ではファイルシステムが決める
type Fixture = { branches: string[]; remotes: string[]; originHead: string | null; head: string | null; ignoreCase: boolean }
type GitLike = { dir: string; run: (args: string[], cwd?: string) => GitResult | Promise<GitResult> }
export type MakeGit = (fixture: Fixture) => GitLike | Promise<GitLike>

const FIXTURE: Fixture = { branches: ['main'], remotes: ['origin/dev', 'origin/main'], originHead: 'origin/main', head: 'main', ignoreCase: false }

function ok(condition: boolean, message: string): void {
  if (!condition) throw new Error(`contract violated: ${message}`)
}

const lines = (text: string) => text.split('\n').filter(Boolean)

const names = async (git: GitLike) => lines((await git.run(['for-each-ref', '--format=%(refname:short)', 'refs/heads'])).stdout)

const add = (git: GitLike, branch: string, path: string, base = 'main') => git.run(['worktree', 'add', '--no-track', '-b', branch, '--', `${git.dir}/${path}`, base])

async function listsLocalBranchNames(make: MakeGit) {
  const git = await make({ ...FIXTURE, branches: ['main', 'wt/b'] })
  const listed = await git.run(['for-each-ref', '--format=%(refname:short)', 'refs/heads'])
  ok(listed.exitCode === 0, 'for-each-ref exits 0')
  ok(JSON.stringify(lines(listed.stdout).sort()) === JSON.stringify(['main', 'wt/b']), `local names, got ${listed.stdout}`)
}

async function listsRefsWithTheSymrefOfOriginHead(make: MakeGit) {
  const git = await make(FIXTURE)
  const listed = await git.run(['for-each-ref', '--sort=-committerdate', '--format=%(refname)%09%(symref)', 'refs/heads', 'refs/remotes'])
  ok(listed.exitCode === 0, 'for-each-ref exits 0')
  const out = lines(listed.stdout)
  ok(out.includes('refs/heads/main\t'), 'a local line is refname, a tab and an empty symref')
  ok(out.includes('refs/remotes/origin/HEAD\trefs/remotes/origin/main'), 'origin/HEAD carries its symref')
  ok(out.includes('refs/remotes/origin/dev\t'), 'a remote line has an empty symref')
}

async function reportsTheCurrentBranchOrNothingWhenDetached(make: MakeGit) {
  const onBranch = await (await make(FIXTURE)).run(['branch', '--show-current'])
  ok(onBranch.exitCode === 0 && onBranch.stdout.trim() === 'main', 'the branch name on a branch')
  const detached = await make({ ...FIXTURE, head: null })
  const none = await detached.run(['branch', '--show-current'])
  ok(none.exitCode === 0 && none.stdout === '', 'nothing when detached')
  const short = await detached.run(['rev-parse', '--short', 'HEAD'])
  ok(short.exitCode === 0 && /^[0-9a-z]{4,}$/.test(short.stdout.trim()), 'a short commit name')
}

async function resolvesRefsQuietly(make: MakeGit) {
  const git = await make(FIXTURE)
  const known = await git.run(['rev-parse', '--verify', '--quiet', 'main^{commit}'])
  ok(known.exitCode === 0 && known.stdout.trim() !== '', 'a known ref prints its commit')
  // --quiet は見つからないときに何も書かず、終了コードだけで知らせる
  const unknown = await git.run(['rev-parse', '--verify', '--quiet', 'nope^{commit}'])
  ok(unknown.exitCode !== 0 && unknown.stderr === '', 'an unknown ref fails silently')
}

async function judgesBranchNames(make: MakeGit) {
  const git = await make(FIXTURE)
  ok((await git.run(['check-ref-format', '--branch', 'wt/fix'])).exitCode === 0, 'a plain name passes')
  for (const bad of ['a b', 'x..y', '-x', 'a.lock']) ok((await git.run(['check-ref-format', '--branch', bad])).exitCode !== 0, `${bad} is refused`)
}

async function addsAWorktreeOnANewBranchWithoutAnUpstream(make: MakeGit) {
  const git = await make(FIXTURE)
  ok((await add(git, 'wt/a', 'w1', 'origin/dev')).exitCode === 0, 'add exits 0')
  ok((await names(git)).includes('wt/a'), 'the branch exists')
  ok((await git.run(['config', '--get', 'branch.wt/a.remote'])).exitCode !== 0, 'no upstream is set')
  // 対照: --no-track が無いと、リモートの追跡ブランチから作ったブランチに upstream が付く
  ok((await git.run(['worktree', 'add', '-b', 'wt/ctl', '--', `${git.dir}/w2`, 'origin/dev'])).exitCode === 0, 'the control add exits 0')
  ok((await git.run(['config', '--get', 'branch.wt/ctl.remote'])).exitCode === 0, 'without --no-track an upstream is set')
}

// 大文字小文字だけ違う名前を git が同じと見るかは実装による。rev-parse と add が食い違わないことを約束する
async function agreesOnABranchThatDiffersOnlyInCase(make: MakeGit) {
  const git = await make({ ...FIXTURE, branches: ['main', 'Fix/Login'] })
  const found = (await git.run(['rev-parse', '--verify', '--quiet', 'refs/heads/fix/login'])).exitCode === 0
  const added = await add(git, 'fix/login', 'w1')
  ok((added.exitCode === 0) === !found, `rev-parse says ${found ? 'exists' : 'absent'} but add exited ${added.exitCode}`)
  if (found) ok(lines(added.stderr).some(line => /^fatal: a branch named .* already exists/.test(line)), `refused with a branch named ... already exists, got ${added.stderr}`)
}

// 失敗の理由は fatal: / error: で始まる最後の行から終わりまで。成功前の "Preparing worktree" が先頭に付くことがある
async function failsWithAFatalLine(make: MakeGit) {
  const git = await make(FIXTURE)
  await add(git, 'wt/a', 'w1')
  for (const failed of [await add(git, 'wt/a', 'w2'), await add(git, 'wt/c', 'w3', 'nope')]) {
    ok(failed.exitCode !== 0, 'add fails')
    ok(lines(failed.stderr).some(line => /^fatal: /.test(line)), `a fatal: line, got ${failed.stderr}`)
  }
}

// 本物の git は、作ったブランチを残したまま、path がすでにあることで失敗する
async function leavesTheNewBranchWhenThePathIsTaken(make: MakeGit) {
  const git = await make(FIXTURE)
  await add(git, 'wt/a', 'w1')
  ok((await add(git, 'wt/b', 'w1')).exitCode !== 0, 'add fails')
  ok((await names(git)).includes('wt/b'), 'the new branch is left behind')
}

async function removesTheWorktreeAndTheBranch(make: MakeGit) {
  const git = await make(FIXTURE)
  await add(git, 'wt/a', 'w1')
  ok((await git.run(['worktree', 'remove', '--force', '--', `${git.dir}/w1`])).exitCode === 0, 'remove exits 0')
  ok((await git.run(['branch', '-D', '--', 'wt/a'])).exitCode === 0, 'branch -D exits 0')
  ok(!(await names(git)).includes('wt/a'), 'the branch is gone')
  ok((await git.run(['worktree', 'remove', '--force', '--', `${git.dir}/w1`])).exitCode !== 0, 'removing again fails')
  ok((await git.run(['branch', '-D', '--', 'wt/a'])).exitCode !== 0, 'deleting again fails')
}

export const GIT_CONTRACT = {
  'lists local branch names': listsLocalBranchNames,
  'lists refs with the symref of origin/HEAD': listsRefsWithTheSymrefOfOriginHead,
  'reports the current branch, and nothing when detached': reportsTheCurrentBranchOrNothingWhenDetached,
  'resolves refs quietly': resolvesRefsQuietly,
  'judges branch names': judgesBranchNames,
  'adds a worktree on a new branch without an upstream': addsAWorktreeOnANewBranchWithoutAnUpstream,
  'agrees on a branch that differs only in case': agreesOnABranchThatDiffersOnlyInCase,
  'fails with a fatal line': failsWithAFatalLine,
  'leaves the new branch when the path is taken': leavesTheNewBranchWhenThePathIsTaken,
  'removes the worktree and the branch': removesTheWorktreeAndTheBranch,
} as const
