// Fuzzy matching for the command palette: subsequence match with a score and the matched positions.
//
// The matcher looks for the best alignment (dynamic programming over query x
// text), not the first one, so "fd" in "Format Document" highlights the two
// word starts instead of the "f" and the "d" inside "Format".

export interface FuzzyMatch {
  /** Higher is better. Only comparable between matches of the same query. */
  score: number;
  /** Indices into the text of the matched characters, ascending. */
  indices: number[];
}

const SCORE_MATCH = 16;
const BONUS_START = 24;
const BONUS_WORD = 18;
const BONUS_CAMEL = 12;
const BONUS_CONSECUTIVE = 14;
const BONUS_CASE = 1;
const PENALTY_GAP = 1;
const PENALTY_GAP_MAX = 8;

function isSeparator(ch: string): boolean {
  return ch === " " || ch === "/" || ch === "." || ch === "-" || ch === "_" || ch === ":" || ch === "\\";
}

/** Bonus for matching at `i`: the start of the text or of a word scores higher. */
function positionBonus(text: string, i: number): number {
  if (i === 0) return BONUS_START;
  const prev = text[i - 1] ?? "";
  const cur = text[i] ?? "";
  if (isSeparator(prev)) return BONUS_WORD;
  if (prev === prev.toLowerCase() && cur !== cur.toLowerCase()) return BONUS_CAMEL;
  return 0;
}

/**
 * Matches `query` as a case-insensitive subsequence of `text`. Returns null
 * when some query character is missing. An empty query matches with score 0.
 * Spaces in the query are ignored, so "go line" matches "Go to Line".
 */
export function fuzzyMatch(query: string, text: string): FuzzyMatch | null {
  const q = query.replace(/\s+/g, "");
  if (q === "") return { score: 0, indices: [] };
  const n = q.length;
  const m = text.length;
  if (n > m) return null;
  const ql = q.toLowerCase();
  const tl = text.toLowerCase();

  // Cheap rejection before the quadratic pass.
  let k = 0;
  for (let j = 0; j < m && k < n; j++) if (tl[j] === ql[k]) k++;
  if (k < n) return null;

  const NEG = -Infinity;
  // best[i][j]: best score of matching q[0..i] with q[i] placed exactly at text[j].
  const best: Float64Array[] = [];
  const from: Int32Array[] = [];
  for (let i = 0; i < n; i++) {
    const row = new Float64Array(m).fill(NEG);
    const back = new Int32Array(m).fill(-1);
    const qc = ql[i];
    for (let j = i; j < m; j++) {
      if (tl[j] !== qc) continue;
      let base = SCORE_MATCH + positionBonus(text, j);
      if (q[i] === text[j]) base += BONUS_CASE;
      if (i === 0) {
        // Leading unmatched characters cost a little, so earlier matches win ties.
        row[j] = base - Math.min(j, PENALTY_GAP_MAX) * PENALTY_GAP;
        continue;
      }
      const prevRow = best[i - 1] as Float64Array;
      let top = NEG;
      let arg = -1;
      for (let p = i - 1; p < j; p++) {
        const v = prevRow[p] as number;
        if (v === NEG) continue;
        const gap = j - p - 1;
        const s = gap === 0 ? v + BONUS_CONSECUTIVE : v - Math.min(gap, PENALTY_GAP_MAX) * PENALTY_GAP;
        if (s > top) {
          top = s;
          arg = p;
        }
      }
      if (arg >= 0) {
        row[j] = top + base;
        back[j] = arg;
      }
    }
    best.push(row);
    from.push(back);
  }

  const last = best[n - 1] as Float64Array;
  let end = -1;
  let score = NEG;
  for (let j = 0; j < m; j++) {
    const v = last[j] as number;
    if (v > score) {
      score = v;
      end = j;
    }
  }
  if (end < 0) return null;

  const indices = new Array<number>(n);
  let j = end;
  for (let i = n - 1; i >= 0; i--) {
    indices[i] = j;
    j = (from[i] as Int32Array)[j] as number;
  }
  return { score, indices };
}

/**
 * Matches a project path, preferring a match inside the file name: a query
 * that matches the base name scores above one that only matches across
 * directories. Indices are into the full path.
 */
export function fuzzyMatchPath(query: string, path: string): FuzzyMatch | null {
  const slash = path.lastIndexOf("/");
  const name = path.slice(slash + 1);
  const inName = fuzzyMatch(query, name);
  if (inName) {
    return { score: inName.score + 1000, indices: inName.indices.map((i) => i + slash + 1) };
  }
  return fuzzyMatch(query, path);
}

/** Splits `text` into runs of matched and unmatched characters, for rendering. */
export function highlightRuns(text: string, indices: readonly number[]): Array<{ text: string; match: boolean }> {
  const set = new Set(indices);
  const runs: Array<{ text: string; match: boolean }> = [];
  for (let i = 0; i < text.length; i++) {
    const match = set.has(i);
    const last = runs[runs.length - 1];
    if (last && last.match === match) last.text += text[i];
    else runs.push({ text: text[i] as string, match });
  }
  return runs;
}
