import type { Offered } from '../../types'
import { branchFromReply, buildNamePrompt, fallbackBranch } from './naming'
import { ask } from './plan'
import type { Plan } from './plan'
import { baseCandidates, expandPath, uniqueBranch, worktreeAddArgs } from './worktree'

const REASON_LIMIT = 300
const MAX_TRIES = 20
// worktree add はチェックアウトで時間がかかることがあるので、$.process.run の既定の 30 秒より長く待つ（上限の 10 分）
const ADD_TIMEOUT_MS = 600_000

// 失敗の理由は `fatal:` か `error:` で始まる最後の行から終わりまで。
// `git worktree add` は失敗の前に "Preparing worktree" を書くため、先頭の行では理由にならない。無ければ最後の行
function* git(args: string[], timeoutMs?: number): Plan<string> {
  const result = yield* ask<'git'>({ op: 'git', args, ...(timeoutMs === undefined ? {} : { timeoutMs }) })
  if (result.exitCode !== 0) {
    const lines = result.stderr.trim().split('\n')
    const start = lines.findLastIndex(line => /^(fatal|error):/.test(line))
    throw new Error((start >= 0 ? lines.slice(start).join(' ') : lines[lines.length - 1]) || `git ${args[0]} failed`)
  }
  return result.stdout
}

function* succeeds(args: string[]): Plan<boolean> {
  return (yield* ask<'git'>({ op: 'git', args })).exitCode === 0
}

type Created = { ok: true; branch: string; path: string } | { ok: false; reason: string }

// 作成から移動までを 1 つにまとめてあるのは、EnterWorktree が送信中に効かないと分かったとき
// { drop } → EnterWorktree → 再送に切り替えやすくするため。失敗したら作ったものを消して理由を返す
export function* createWorktree(offered: Offered, message: string, chosen: string | null): Plan<Created> {
  const { root, settings } = offered
  let made: { branch: string; path: string } | null = null
  // add を始めたブランチ。add が途中で失敗すると、本物の git は -b のブランチを残すことがある
  let adding: string | null = null
  try {
    const { home, now } = yield* ask<'context'>({ op: 'context' })
    const reply = yield* ask<'model'>({ op: 'model', model: settings.generation_model, prompt: buildNamePrompt(settings.branch_instructions, message) })

    const existing = new Set((yield* git(['for-each-ref', '--format=%(refname:short)', 'refs/heads'])).split('\n').filter(Boolean))
    let branch: string | undefined
    for (const candidate of [branchFromReply(settings.branch_prefix, reply), fallbackBranch(settings.branch_prefix, message, new Date(now))]) {
      if (candidate === null) continue
      let name = uniqueBranch(candidate, existing)
      // 大文字小文字の扱いは git（と置き場所のファイルシステム）に任せる。既存の `Fix/Login` があると `fix/login` も当たる
      for (let tries = 0; tries < MAX_TRIES && (yield* succeeds(['rev-parse', '--verify', '--quiet', `refs/heads/${name}`])); tries++) {
        existing.add(name)
        name = uniqueBranch(candidate, existing)
      }
      if (yield* succeeds(['check-ref-format', '--branch', name])) {
        branch = name
        break
      }
    }
    if (branch === undefined) throw new Error('no valid branch name (check branch_prefix)')

    const path = expandPath(settings.worktree_path, { repo: root, branch, home })
    if (yield* ask<'exists'>({ op: 'exists', path })) throw new Error(`${path} already exists`)

    let base: string | undefined
    for (const candidate of chosen === null ? baseCandidates(settings.worktree_base) : [chosen]) {
      if (yield* succeeds(['rev-parse', '--verify', '--quiet', `${candidate}^{commit}`])) {
        base = candidate
        break
      }
    }
    if (base === undefined) throw new Error(`base not found (${chosen ?? settings.worktree_base})`)

    adding = branch
    yield* git(worktreeAddArgs(branch, path, base), ADD_TIMEOUT_MS)
    made = { branch, path }

    const refused = yield* ask<'enter'>({ op: 'enter', path })
    if (refused !== null) throw new Error(`EnterWorktree failed: ${refused}`)
    return { ok: true, branch, path }
  } catch (err) {
    let reason = `Could not create the worktree: ${err instanceof Error ? err.message : String(err)}`
    if (made !== null) {
      // EnterWorktree が移したあとで失敗すると、セッションは消す worktree の中にいる。main のルートは消えないのでそこで走らせる
      const removed = yield* ask<'git'>({ op: 'git', args: ['worktree', 'remove', '--force', '--', made.path], cwd: root })
      const deleted = yield* ask<'git'>({ op: 'git', args: ['branch', '-D', '--', made.branch], cwd: root })
      if (removed.exitCode !== 0 || deleted.exitCode !== 0) reason += ` (cleanup failed: remove ${made.path} and branch ${made.branch} by hand)`
    }
    // add が「その名前のブランチはある」と断ったときは、他者が先に作ったもの。消さない
    if (made === null && adding !== null && !/a branch named .* already exists/.test(reason)) {
      // 名前は git に「無い」と確かめてあるので、残っていれば add が作った自分のもの。
      // worktree の置き場所は他者のものかもしれないので消さない
      const left = yield* ask<'git'>({ op: 'git', args: ['rev-parse', '--verify', '--quiet', `refs/heads/${adding}`], cwd: root })
      if (left.exitCode === 0) {
        const deleted = yield* ask<'git'>({ op: 'git', args: ['branch', '-D', '--', adding], cwd: root })
        if (deleted.exitCode !== 0) reason += ` (cleanup failed: remove branch ${adding} by hand)`
      }
    }
    return { ok: false, reason: reason.slice(0, REASON_LIMIT) }
  }
}
