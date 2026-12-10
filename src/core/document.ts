/** Lossless GABC edits: never reserialize lyrics, headers, or musical notation. */
export interface Note {
  id: string;
  index: number;
  offset: number;
  rootOffset: number;
  insertion: number;
  repeat: number;
  group: string;
  lyric: string;
  gabc: string;
  pitch: string;
  staffPosition: string;
}

export interface Chord {
  note: string;
  text: string;
  dx: number;
  dy: number;
  autoX: number;
  autoRaise: number;
  /** `dx`/`dy` are offsets read from a `\CA` hook: automatic and manual
   * together. Layout splits them, and the score keeps the split as unedited. */
  saved?: boolean;
}

/** What the editor and chord layout need from a score: GABC or LilyPond. */
export interface ChordDocument {
  chords: Chord[];
  readonly notes: readonly { id: string; index: number }[];
  readonly name: string;
  readonly dirty: boolean;
  /** Whether manual chord offsets (`dx`, `dy`) are saved in the file. */
  readonly offsets: boolean;
  /** Free text printed after the score; empty when there is none. */
  sheetNotes: string;
  note(id: string): { id: string; index: number };
  setChord(id: string, text: string): void;
  removeChord(id: string): void;
  serialize(): string;
  /** Layout has split a saved chord's offsets; this is not an edit. */
  settle?(chord: Chord): void;
}

const PREFIX = '[nv:\\hbox to0pt{\\kern-\\csname gre@dimen@lastglyphwidth\\endcsname\\GreSetTextAboveLines{';
const GLYPH_PREFIX = PREFIX.replace('[nv:', '[gv:');
const SUFFIX = '}\\csname gre@currenttextabovelines\\endcsname\\hss}]';
/** `legacy`: an old long hook; a changed file gets the short form instead. */
interface Annotation { offset: number; chord: Chord; tag: string; legacy: boolean }
const same = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b);

function separator(source: string): RegExpExecArray {
  const match = /^(?:\uFEFF)?[^\S\r\n]*%%[^\S\r\n]*(?:\r?\n|$)/m.exec(source);
  if (!match) throw new Error('Missing GABC header separator (%% on its own line).');
  return match;
}

export function bodyStart(source: string): number {
  const match = separator(source);
  return match.index + match[0].length;
}

interface Header { name: string; value: string; start: number; end: number }
/** Headers as Gregorio reads them: a value ends with `;` (or `;;`) at the end
 * of a line, so it may span lines. `start`/`end` cover whole lines.
 */
function readHeaders(source: string): Header[] {
  const head = source.slice(0, separator(source).index);
  return [...head.matchAll(/^([\w-]+):([\s\S]*?);;?[^\S\r\n]*(?:\r?\n|$)/gm)]
    .map(m => ({ name: m[1], value: m[2].trim(), start: m.index, end: m.index + m[0].length }));
}

/** The header that holds the notes printed after the score. */
const NOTES_HEADER = 'sheet-notes';

/** Notes as Neumes writes them. Gregorio writes a line break as `\string\n`,
 * so a following word would join that control word and lose the space after
 * it: every line after the first starts with a space, which TeX skips.
 */
function encodeNotes(notes: string, eol: string): string {
  const lines = notes.replace(/\r\n?/g, '\n').trim().split('\n').map(line => line.trim());
  if (!lines.join('')) return '';
  for (const line of lines) {
    // Gregorio would end the header here, or the score's headers.
    if (line.endsWith(';')) throw new Error('A line of the notes cannot end with “;”.');
    if (line === '%%') throw new Error('A line of the notes cannot be “%%”.');
  }
  return `${NOTES_HEADER}: ${lines.map((line, i) => i && line ? ` ${line}` : line).join(eol)}${lines.length > 1 ? ';;' : ';'}${eol}`;
}

function decodeNotes(value: string): string {
  return value.replace(/\r\n?/g, '\n').split('\n').map(line => line.trim()).join('\n');
}

export function bracketEnd(source: string, start: number): number {
  const end = source.indexOf(']', start);
  if (end < 0) throw new Error('Unclosed GABC annotation.');
  return end + 1;
}

/** A recognized chord symbol. Text above the staff that someone else wrote
 * (`<alt>`, `^"…"`) is only taken as a chord when it is one of these.
 */
export function validChord(text: string): boolean {
  const normalized = text.replaceAll('♯', '#').replaceAll('♭', 'b').replaceAll('−', '-').replace(/[()]/g, '');
  return normalized.trim().length > 0 && normalized.trim().split(/\s+/).every(word =>
    /^(N\.C\.|NC)$/.test(word) || (word.split('/').length <= 2 && word.split('/').every(part =>
      /^[A-G][#b]?(?:(?:maj|min|dim|aug|sus|add|omit|no|m|M|Δ|°|ø|[+\-#b.])|\d)*$/.test(part))));
}

/** Any text a person may type as a chord: one line, without the characters that
 * TeX or the score formats treat specially.
 */
export function validChordText(text: string): boolean {
  return text.trim().length > 0 && text.length <= 40 && !/[\x00-\x1f\x7f[\]{}\\%$&_^~"]/.test(text);
}

function decode(content: string): Omit<Chord, 'note'> | undefined {
  if (validChord(content)) return { text: content, dx: 0, dy: 0, autoX: 0, autoRaise: 0 };
  const match = /^\\kern (-?[\d.]+)bp\\raise (-?[\d.]+)bp\\hbox\{\\raise (-?[\d.]+)bp\\hbox\{\\fontsize\{9bp\}\{11bp\}\\selectfont\\upshape\\bfseries ([\s\S]*)\}\}$/.exec(content);
  if (!match) return;
  const text = match[4].replaceAll('\\ensuremath{\\sharp}', '♯').replaceAll('\\ensuremath{\\flat}', '♭')
    .replaceAll('\\char40 ', '(').replaceAll('\\char41 ', ')');
  const numbers = match.slice(1, 4).map(Number);
  // Neumes wrote this hook, so its text is whatever was typed.
  if (!validChordText(text) || !numbers.every(Number.isFinite)) return;
  return { text, dx: numbers[0], autoRaise: numbers[1], dy: numbers[2], autoX: 0 };
}

/** Chord hooks as Neumes writes them; `tex/neumes-chords.tex` defines the
 * macros. Offsets are bp from a chord centered on a punctum at the start of
 * the note's glyph (rightward, upward).
 */
const CHORD_HOOK = /^\[[ng]v:(?:\\CB\{(\d+)\})?\\(?:C\{([^{}]*)\}|CA\{(-?[\d.]+)\}\{(-?[\d.]+)\}\{([^{}]*)\})\]$/;
const bp = (n: number) => String(Math.round(n * 100) / 100 || 0);
const repeated = (note: Note) => /^[a-mA-M][sv]{2}/.test(note.gabc);

/** The note whose hook carries a chord, which is not always the chord's own
 * note. `glyph`: a glyph-level hook (`gv`) instead of a note-level one (`nv`).
 */
export function chordAnchor(notes: readonly Note[], note: Note): { anchor: Note; glyph: boolean } {
  if (!repeated(note)) return { anchor: note, glyph: false };
  // Gregorio drops note hooks on repeated notes (hsss, hvv); a glyph hook
  // survives, but moves the notes when another note follows directly
  // (ivvHG). The next note's own hook moves nothing.
  const last = notes.filter(n => n.rootOffset === note.rootOffset).at(-1)!;
  const next = notes[last.index + 1];
  if (next && next.rootOffset === note.insertion && !repeated(next)) return { anchor: next, glyph: false };
  return { anchor: last, glyph: true };
}

function decodeHook(tag: string): { chord: Omit<Chord, 'note'>; back: number } | undefined {
  const match = CHORD_HOOK.exec(tag);
  if (!match) return;
  const text = (match[2] ?? match[5]).replaceAll('\\char40 ', '(').replaceAll('\\char41 ', ')');
  const x = Number(match[3] ?? 0), y = Number(match[4] ?? 0);
  if (!validChordText(text) || ![x, y].every(Number.isFinite)) return;
  return { chord: { text, dx: x, dy: y, autoX: 0, autoRaise: 0, saved: true }, back: Number(match[1] ?? 0) };
}

function encode(chord: Chord, note: Note, anchor: Note, glyph: boolean): string {
  if (!validChordText(chord.text)) throw new Error(`Unsupported chord: ${chord.text}`);
  if (![chord.dx, chord.dy, chord.autoX, chord.autoRaise].every(Number.isFinite)) throw new Error('Offsets must be finite.');
  // Gregorio ends the note group at a literal parenthesis, even inside [nv:…].
  const text = chord.text.replaceAll('#', '♯').replaceAll('(', '\\char40 ').replaceAll(')', '\\char41 ');
  const x = bp(chord.dx + chord.autoX), y = bp(chord.dy + chord.autoRaise);
  const back = anchor.index - note.index;
  return `[${glyph ? 'gv' : 'nv'}:${back ? `\\CB{${back}}` : ''}${x === '0' && y === '0' ? `\\C{${text}}` : `\\CA{${x}}{${y}}{${text}}`}]`;
}

function plainLyric(raw: string): string {
  return raw.replace(/%[^\r\n]*/g, '').replace(/<v>[\s\S]*?<\/v>/g, '').replace(/<[^>]*>/g, '').replace(/\[[^\]]*\]/g, '').replace(/[{}*_]/g, '').trim();
}

function extractNotes(source: string): Note[] {
  const notes: Note[] = [];
  let i = bodyStart(source), inside = false, boundary = true, group = 0;
  let lyricStart = i, lyric = '', refPosition = 9, refDiatonic = 28, flatClef = false;
  const accidentals = new Map<number, string>();
  while (i < source.length) {
    const ch = source[i];
    if (ch === '%') { i = source.indexOf('\n', i) < 0 ? source.length : source.indexOf('\n', i) + 1; continue; }
    if (ch === '[') { i = bracketEnd(source, i); continue; }
    if (!inside && ch === '<') {
      const close = source.startsWith('<v>', i) ? source.indexOf('</v>', i) : source.indexOf('>', i);
      if (close < 0) throw new Error('Unclosed lyric markup.');
      i = close + (source.startsWith('<v>', i) ? 4 : 1); continue;
    }
    if (ch === '(') {
      if (inside) throw new Error('Nested music parentheses are unsupported.');
      lyric = plainLyric(source.slice(lyricStart, i));
      if (/\s/.test(source.slice(lyricStart, i))) accidentals.clear();
      inside = true; boundary = true; i++; continue;
    }
    if (ch === ')') { inside = false; boundary = true; lyricStart = ++i; continue; }
    if (!inside) { i++; continue; }
    if (ch === '@' || ch === '|') throw new Error('Fused-neume and NABC notation are not yet supported.');
    const clef = /^(c|f)(b?)([1-4])/.exec(source.slice(i));
    if (clef) {
      refPosition = 3 + (Number(clef[3]) - 1) * 2;
      refDiatonic = clef[1] === 'c' ? 28 : 24;
      flatClef = !!clef[2]; accidentals.clear(); i += clef[0].length; boundary = true; continue;
    }
    if (/[a-mA-M]/.test(ch)) {
      const pos = ch.toLowerCase().charCodeAt(0) - 97;
      if (/[xy#+]/.test(source[i + 1] ?? ' ')) {
        accidentals.set(pos, source[i + 1] === 'x' ? '♭' : source[i + 1] === '#' ? '♯' : '');
        i += 2; continue;
      }
      if (boundary) group++;
      boundary = false;
      const root = i;
      let end = i + 1;
      while (end < source.length) {
        if (source[end] === '[') { end = bracketEnd(source, end); continue; }
        if (/[a-mA-M/!()%,;:`zZ\s@|]/.test(source[end])) break;
        end++;
      }
      const token = source.slice(root, end);
      const diatonic = refDiatonic + pos - refPosition;
      const letter = 'CDEFGAB'[((diatonic % 7) + 7) % 7];
      const accidental = accidentals.get(pos) ?? (flatClef && letter === 'B' ? '♭' : '');
      const repeats = /^[a-mA-M]([sv]+)/.exec(token)?.[1].length ?? 1;
      for (let repeat = 0; repeat < repeats; repeat++) {
        notes.push({ id: `n${notes.length + 1}`, index: notes.length,
          offset: repeat === 0 ? root : root + 1 + repeat, rootOffset: root, insertion: end, repeat,
          group: `g${group}`, lyric, gabc: token.replace(/\[[^\]]*\]/g, ''),
          pitch: `${letter}${accidental}${Math.floor(diatonic / 7)}`, staffPosition: ch.toLowerCase() });
      }
      i = end; continue;
    }
    if (/[/!\s,;:`zZ]/.test(ch)) boundary = true;
    if (ch === ':' || ch === ';') accidentals.clear();
    i++;
  }
  if (inside) throw new Error('Unclosed music parentheses.');
  if (!notes.length) throw new Error('No supported notes found in this GABC file.');
  return notes;
}

export class ScoreDocument implements ChordDocument {
  readonly offsets = true;
  readonly original: string;
  readonly music: string;
  readonly notes: Note[];
  readonly headers: Record<string, string>;
  chords: Chord[] = [];
  sheetNotes = '';
  private initial: Chord[] = [];
  private initialNotes = '';
  private annotations: Annotation[] = [];
  /** The notes header as written, and where it was; not part of `music`. */
  private notesHeader?: { offset: number; tag: string };

  constructor(source: string) {
    this.original = source;
    const start = bodyStart(source);
    const headers = readHeaders(source);
    this.headers = Object.fromEntries(headers.map(h => [h.name, h.value]));
    const notes = headers.find(h => h.name === NOTES_HEADER);
    this.sheetNotes = this.initialNotes = decodeNotes(notes?.value ?? '');
    const removals: { start: number; end: number; chord: Omit<Chord, 'note'>; repeat: number; tag: string; before: boolean; legacy?: boolean; back?: number }[] = [];
    let i = start;
    while (i < source.length) {
      if (source[i] === '%') { const n = source.indexOf('\n', i); i = n < 0 ? source.length : n + 1; continue; }
      if (source.startsWith('<v>', i)) { const n = source.indexOf('</v>', i); if (n < 0) throw new Error('Unclosed <v> tag.'); i = n + 4; continue; }
      let end: number, content: string | undefined, before = true, repeat = 0, autoX = 0;
      if (source.startsWith('<alt>', i)) {
        const n = source.indexOf('</alt>', i); if (n < 0) throw new Error('Unclosed <alt> tag.');
        end = n + 6; content = source.slice(i + 5, n);
      } else if (source[i] === '[') {
        end = bracketEnd(source, i);
        const tag = source.slice(i, end);
        const hook = decodeHook(tag);
        if (hook) { removals.push({ start: i, end, chord: hook.chord, repeat: 0, back: hook.back, tag, before: false }); i = end; continue; }
        if (tag.startsWith('[alt:')) content = tag.slice(5, -1);
        else if (tag.startsWith('[gv:\\GreSetTextAboveLines{')) content = tag.slice('[gv:\\GreSetTextAboveLines{'.length, -2);
        else if ((tag.startsWith(PREFIX) || tag.startsWith(GLYPH_PREFIX)) && tag.endsWith(SUFFIX)) {
          before = false; content = tag.slice(PREFIX.length, -SUFFIX.length);
          const marker = /^\\csname neumes@(\d+)@(-?[\d.]+)\\endcsname/.exec(content);
          if (marker) { repeat = Number(marker[1]); autoX = Number(marker[2]); content = content.slice(marker[0].length); }
        }
      } else { i++; continue; }
      const chord = content === undefined ? undefined : decode(content);
      if (chord) {
        chord.autoX = autoX;
        // Subtracting fractional layout offsets can introduce floating-point noise.
        chord.dx = Number((chord.dx - autoX).toPrecision(15));
        // Neumes' old long hooks are the ones placed after their note.
        removals.push({ start: i, end, chord, repeat, tag: source.slice(i, end), before, legacy: !before });
      }
      i = end;
    }
    // Like chords, the notes are not music: editing them never changes it.
    let music = notes ? source.slice(0, notes.start) : '', previous = notes?.end ?? 0;
    if (notes) this.notesHeader = { offset: notes.start, tag: source.slice(notes.start, notes.end) };
    const pending: { offset: number; removal: typeof removals[number] }[] = [];
    for (const removal of removals) {
      music += source.slice(previous, removal.start);
      pending.push({ offset: music.length, removal }); previous = removal.end;
    }
    this.music = music + source.slice(previous);
    this.notes = extractNotes(this.music);
    for (const { offset, removal } of pending) {
      let target: Note | undefined;
      // A short hook belongs to the note `back` notes before the one it follows.
      if (removal.back !== undefined) target = this.notes[(this.notes.filter(n => n.rootOffset < offset).at(-1)?.index ?? -1) - removal.back];
      else {
        const base = removal.before ? this.notes.find(n => n.offset >= offset) : this.notes.filter(n => n.rootOffset < offset && n.repeat === 0).at(-1);
        target = base && this.notes.find(n => n.rootOffset === base.rootOffset && n.repeat === removal.repeat);
      }
      if (!target) throw new Error('A chord annotation has no valid note target.');
      if (this.chords.some(c => c.note === target.id)) throw new Error(`Multiple annotations on ${target.id}.`);
      const chord = { note: target.id, ...removal.chord };
      this.chords.push(chord); this.annotations.push({ offset, chord: { ...chord }, tag: removal.tag, legacy: !!removal.legacy });
    }
    this.initial = this.chords.map(c => ({ ...c }));
  }

  get name(): string { return this.headers['sheet-title'] || this.headers.name || 'Untitled chant'; }
  get dirty(): boolean {
    // Layout adapts to the preview's font and width without turning an unchanged
    // open/save into a rewrite. Automatic placement is committed with user edits.
    const ordered = (chords: Chord[]) => [...chords].sort((a, b) => this.note(a.note).index - this.note(b.note).index).map(c => ({ note: c.note, text: c.text, dx: c.dx, dy: c.dy }));
    return !same(ordered(this.chords), ordered(this.initial)) || this.sheetNotes !== this.initialNotes;
  }
  note(id: string): Note {
    const note = this.notes.find(n => n.id === id);
    if (!note) throw new Error(`Unknown note: ${id}`);
    return note;
  }
  setChord(id: string, text: string): void {
    this.note(id);
    if (!validChordText(text)) throw new Error(`Unsupported chord: ${text}`);
    // Saved as ♯ (TeX can't take #), so it is ♯ from the start.
    text = text.replaceAll('#', '♯');
    const existing = this.chords.find(c => c.note === id);
    if (existing) existing.text = text;
    else this.chords.push({ note: id, text, dx: 0, dy: 0, autoX: 0, autoRaise: 0 });
  }
  removeChord(id: string): void { this.note(id); this.chords = this.chords.filter(c => c.note !== id); }
  settle(chord: Chord): void {
    const { dx, dy, autoX, autoRaise } = chord;
    for (const c of [...this.initial, ...this.annotations.map(a => a.chord)]) {
      if (c.note === chord.note && c.saved) { Object.assign(c, { dx, dy, autoX, autoRaise }); delete c.saved; }
    }
  }
  serialize(): string {
    if (!this.dirty) return this.original;
    const insertions = this.chords.filter(c => c.text).map(chord => {
      const note = this.note(chord.note);
      const unchanged = this.annotations.find(a => !a.legacy && same(a.chord, chord));
      const { anchor, glyph } = chordAnchor(this.notes, note);
      return { offset: unchanged?.offset ?? anchor.insertion, text: unchanged?.tag ?? encode(chord, note, anchor, glyph), index: note.index };
    });
    const notes = this.sheetNotes === this.initialNotes ? this.notesHeader?.tag ?? '' : encodeNotes(this.sheetNotes, /\r\n/.test(this.original) ? '\r\n' : '\n');
    // New notes go last among the headers.
    if (notes) insertions.push({ offset: this.notesHeader?.offset ?? separator(this.music).index, text: notes, index: -1 });
    insertions.sort((a, b) => a.offset - b.offset || a.index - b.index);
    let result = '', previous = 0;
    for (const insertion of insertions) { result += this.music.slice(previous, insertion.offset) + insertion.text; previous = insertion.offset; }
    return result + this.music.slice(previous);
  }
  previewBody(): string {
    // UTF-16-length-preserving removal is essential for renderer sourceIndex.
    return this.music.slice(bodyStart(this.music)).replace(/%[^\r\n]*/g, text => ' '.repeat(text.length));
  }
}

/** Stable across chord edits; agents can reject a changed musical source. */
export function revision(doc: ScoreDocument): string {
  let hash = 2166136261;
  for (let i = 0; i < doc.music.length; i++) hash = Math.imul(hash ^ doc.music.charCodeAt(i), 16777619);
  return (hash >>> 0).toString(16).padStart(8, '0');
}
