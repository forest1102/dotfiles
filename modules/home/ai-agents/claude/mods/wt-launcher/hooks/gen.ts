// 種を固定した小さな乱数生成器と性質テスト用の forAll。失敗したら種と入力を報告する
export type Rng = {
  next: () => number
  int: (min: number, max: number) => number
  pick: <T>(items: readonly T[]) => T
  bool: () => boolean
}

function mulberry32(seed: number): Rng {
  let a = seed >>> 0
  const next = () => {
    a = (a + 0x6d2b79f5) >>> 0
    let t = a
    t = Math.imul(t ^ (t >>> 15), t | 1)
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61)
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296
  }
  return {
    next,
    int: (min, max) => min + Math.floor(next() * (max - min + 1)),
    pick: items => items[Math.floor(next() * items.length)] as never,
    bool: () => next() < 0.5,
  }
}

const ALPHABET = [
  'a', 'b', 'z', 'A', 'Z', '0', '9', ' ', ' ', '-', '_', '/', '.', '\n', '\t', '"', '\\', '{', '}', '$', '&', '$&', "$'",
  '{{message}}', '{{project}}', 'あ', '漢', '😀', '👨‍👩‍👧', 'é',
]

export function text(r: Rng, maxLen = 24): string {
  const n = r.int(0, maxLen)
  let out = ''
  for (let i = 0; i < n; i++) out += r.pick(ALPHABET)
  return out
}

export function words(r: Rng, maxLen = 12): string {
  const n = r.int(1, maxLen)
  let out = ''
  for (let i = 0; i < n; i++) out += r.pick(['a', 'b', 'x', 'y', 'fix', 'login', '1', '-', '/'])
  return out
}

export function forAll<T>(seed: number, count: number, gen: (r: Rng) => T, prop: (input: T) => void): void {
  for (let i = 0; i < count; i++) {
    const input = gen(mulberry32(seed + i))
    try {
      prop(input)
    } catch (err) {
      const reason = err instanceof Error ? err.message : String(err)
      throw new Error(`property failed (seed ${seed + i}) for ${JSON.stringify(input)}: ${reason}`)
    }
  }
}
