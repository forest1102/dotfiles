const KNOWN = /\{(?:repo|repoName|branch|name)\}/g

// 絶対パスだけを受け取る。`..` は根より上に行かない
function normalizePath(path: string): string {
  const parts: string[] = []
  for (const part of path.split('/')) {
    if (part === '' || part === '.') continue
    if (part === '..') parts.pop()
    else parts.push(part)
  }
  return `/${parts.join('/')}`
}

export function isInside(root: string, path: string): boolean {
  const base = normalizePath(root)
  const target = normalizePath(path)
  return target !== base && target.startsWith(base === '/' ? '/' : `${base}/`)
}

// テンプレートが使ってよいのは既知のプレースホルダーだけ。波括弧が他に残るものは設定として無効
export function isTemplate(value: string): boolean {
  return !/[{}]/.test(value.replace(KNOWN, ''))
}

// 置換は 1 回だけ。値の中の `{…}` は展開しない。相対パスは repo からの相対とみなす
export function expandPath(template: string, vars: { repo: string; branch: string; home: string }): string {
  const isHome = template === '~' || template.startsWith('~/')
  const body = isHome ? template.slice(1) : template
  const name = vars.branch.replaceAll('/', '-')
  const values = new Map([
    ['{repo}', vars.repo],
    ['{repoName}', vars.repo.split('/').filter(Boolean).pop() ?? ''],
    ['{branch}', vars.branch],
    ['{name}', name],
  ])
  const filled = (isHome ? vars.home : '') + body.replace(KNOWN, key => values.get(key) ?? '')
  return normalizePath(filled.startsWith('/') ? filled : `${vars.repo}/${filled}`)
}

// 既存のブランチと同じ名前、または `a` と `a/b` のように ref として両立しない名前。
// 大文字小文字は区別しない（macOS の既定のファイルシステムでは `Fix/Login` と `fix/login` が同じ ref になる）
function clashes(name: string, existing: ReadonlySet<string>): boolean {
  const mine = name.toLowerCase()
  for (const other of existing) {
    const theirs = other.toLowerCase()
    if (theirs === mine || theirs.startsWith(`${mine}/`) || mine.startsWith(`${theirs}/`)) return true
  }
  return false
}

// 祖先にあたるブランチがあると、後ろに何を付けても作れない（`fix` があると `fix/x-2` も不可）。
// そのときは祖先の直後の `/` を `-` にして平らにする（`fix-x`）
export function uniqueBranch(branch: string, existing: ReadonlySet<string>): string {
  const ancestor = (name: string) => [...existing].find(other => name.toLowerCase().startsWith(`${other.toLowerCase()}/`))
  let flat = branch
  for (let parent = ancestor(flat); parent !== undefined; parent = ancestor(flat)) flat = `${parent}-${flat.slice(parent.length + 1)}`
  let name = flat
  for (let n = 2; clashes(name, existing); n++) name = `${flat}-${n}`
  return name
}

// 先頭から順に `git rev-parse --verify` を試し、最初に通ったものを起点にする
export function baseCandidates(base: string): string[] {
  if (base === 'default-branch') return ['origin/HEAD', 'main', 'master']
  if (base === 'head') return ['HEAD']
  return [base]
}

// --no-track: リモートの追跡ブランチを起点にしても、新しいブランチに upstream を付けない
export function worktreeAddArgs(branch: string, path: string, base: string): string[] {
  return ['worktree', 'add', '--no-track', '-b', branch, '--', path, base]
}
