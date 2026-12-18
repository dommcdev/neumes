import { bodyStart, chordAnchor, ScoreDocument, type ChordDocument } from './document.ts';
import { ENGRAVING, FONT, INITIAL_FONT, CHORD_FONT } from './engraving.ts';
export { FONT, CHORD_FONT } from './engraving.ts';

// Exsurge is a vendored, legacy JS API. Keep that boundary confined here.
export type Exsurge = Record<string, any>;
export interface TextMeasurer {
  font: string;
  textRendering?: 'auto' | 'optimizeSpeed' | 'optimizeLegibility' | 'geometricPrecision';
  measureText(text: string): { width: number; actualBoundingBoxLeft: number; actualBoundingBoxAscent: number; actualBoundingBoxDescent: number };
}
export interface Position {
  note: string;
  index: number;
  group: string;
  staff: number;
  x: number;
  noteWidth: number;
  y: number;
  noteY: number;
  glyphX: number;
}
export interface Staff { svg: string; width: number; height: number; advance: number }
/** `echoes`: further engravings of a note (a LilyPond variable used twice),
 * which show its chord too but are not editing targets. */
export interface Echo { note: string; staff: number; x: number; y: number }
export interface Preview { staves: Staff[]; positions: Position[]; width: number; echoes?: Echo[] }
export const SCORE_WIDTH = ENGRAVING.scoreWidth;

export function escapeXml(text: string): string {
  return text.replace(/[&<>"']/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&apos;' }[c]!));
}

/** Hide Gregorio-only controls without adding spaces to the lyrics. Translate
 * Exsurge's shortened UTF-16 offsets back to the untouched musical source.
 */
export function prepareRendererSource(body: string): { source: string; originalOffset: (index: number) => number } {
  const removed: { offset: number; length: number }[] = [];
  let skipped = 0;
  // Do not interpret control-like text inside annotations or verbatim blocks.
  const source = body.replace(/(\[[^\]]*\]|<v>[\s\S]*?<\/v>)|<clear\s*\/?>/g, (text: string, literal: string | undefined, offset: number) => {
    if (literal !== undefined) return text;
    removed.push({ offset: offset - skipped, length: text.length });
    skipped += text.length;
    return '';
  });
  return {
    source,
    originalOffset(index) {
      let original = index;
      for (const removal of removed) {
        if (removal.offset > index) break;
        original += removal.length;
      }
      return original;
    },
  };
}

export function renderScore(doc: ScoreDocument, e: Exsurge, measure: TextMeasurer, width: number = SCORE_WIDTH): Preview {
  if (!Number.isFinite(width) || width < 200 || width > 4000) throw new Error('Score width must be between 200 and 4000.');
  const ctxt = new e.ChantContext();
  ctxt.textMeasuringStrategy = e.TextMeasuringStrategy.Canvas;
  ctxt.canvasCtxt = measure;
  // Chromium otherwise rounds CFF font advances to whole screen pixels. That
  // changes syllable spacing with scale and disagrees with TeX and native Skia.
  measure.textRendering = 'geometricPrecision';
  ctxt.setGlyphScaling(ENGRAVING.punctumWidth / 100);
  ctxt.staffInterval = ENGRAVING.staffInterval;
  ctxt.staffLineWeight = ENGRAVING.staffLineWeight;
  ctxt.setFont(FONT, ENGRAVING.lyricSize);
  ctxt.textStyles.lyric.size = ENGRAVING.lyricSize;
  ctxt.textStyles.dropCap.font = INITIAL_FONT;
  ctxt.textStyles.dropCap.size = ENGRAVING.initialSize;
  ctxt.textStyles.annotation.size = ENGRAVING.annotationSize;
  ctxt.interSyllabicMultiplier = 3.2;
  // Respect phrase starts when line breaking, even when this leaves more glue
  // to stretch than Exsurge's default half a staff interval.
  ctxt.maxExtraSpaceInStaffIntervals = Infinity;
  ctxt.rubricColor = '#000';
  ctxt.specialCharProperties.fill = '#000';
  ctxt.textStyles.annotation.prefix = '<b>';
  ctxt.activeClef = e.Clef.default();
  const { source, originalOffset } = prepareRendererSource(doc.previewBody());
  const mappings = [], translations: unknown[] = [];
  let offset = 0;
  // The convenience parser drops leading whitespace without correcting offsets.
  for (const raw of e.Gabc.splitWords(source)) {
    const word = raw.trim();
    if (word) mappings.push(e.Gabc.createMappingFromWord(ctxt, word, offset + raw.length - raw.trimStart().length, translations));
    offset += raw.length + 1;
  }
  const last = mappings.at(-1);
  if (last?.notations.length) last.notations.at(-1).trailingSpace = 0;
  const score = new e.ChantScore(ctxt, mappings, doc.headers['initial-style'] !== '0');
  const office = doc.headers['office-part'] || '';
  const offices: Record<string, string> = { Introit: 'Intr.', Gradual: 'Grad.', Graduale: 'Grad.', Alleluia: 'All.', Tract: 'Tract.', Sequence: 'Seq.', Offertory: 'Offert.', Communion: 'Comm.', Hymn: 'Hymn.', Hymnus: 'Hymn.', Antiphona: 'Ant.', Responsorium: 'Resp.', Communio: 'Comm.', Offertorium: 'Offert.', Introitus: 'Intr.', Tractus: 'Tract.', Sequentia: 'Seq.', Varia: 'Va.' };
  const annotations = [offices[office] || office, doc.headers.mode ? `${doc.headers.mode}.` : ''].filter(Boolean);
  if (annotations.length) score.annotation = new e.Annotations(ctxt, ...annotations.map(escapeXml));
  score.performLayout(ctxt);
  // Keep the opening of a new phrase with its following syllable.
  for (let i = 0; i < score.notations.length; i++) {
    if (!(score.notations[i] instanceof e.DoubleBar)) continue;
    let syllables = 0;
    for (const next of score.notations.slice(i + 1)) {
      if (next.lyrics.some((lyric: any) => lyric.text)) syllables++;
      if (syllables >= 2 || next.isDivider) break;
      next.keepWithNext = true;
    }
  }
  // Reserve the same initial box as Gregorio, regardless of the letter width.
  if (score.dropCap) {
    score.dropCap.padding = (ENGRAVING.initialWidth + ENGRAVING.initialSideSpace - score.dropCap.bounds.width) / 2;
  }
  score.layoutChantLines(ctxt, width);
  // Rebuild the last system without justification (\gresetlastline{ragged}).
  const final = score.lines.at(-1);
  ctxt.activeClef = final.startingClef.clone();
  ctxt.maxExtraSpaceInStaffIntervals = 0;
  const ragged = new e.ChantLine(score);
  ragged.buildFromChantNotationIndex(ctxt, final.notationsStartIndex, width);
  ragged.performLayout(ctxt);
  ragged.bounds.y = final.bounds.y;
  ragged.elementIndex = final.elementIndex;
  score.lines[score.lines.length - 1] = ragged;
  const defs = Object.values(ctxt.defs).join('') + ctxt.createStyle();
  const body = bodyStart(doc.music);
  const wanted = new Map(doc.notes.map(n => [n.offset - body, n]));
  // Initio debilis includes '-' in Exsurge's sourceIndex.
  for (const n of doc.notes) if (doc.music[n.offset - 1] === '-') wanted.set(n.offset - body - 1, n);
  const staves: Staff[] = [], positions: Position[] = [], found = new Set<string>();
  for (const line of score.lines) {
    const staff = staves.length;
    // Gregorio puts the lyric baseline 24pt below the bottom staff line.
    // Exsurge normally varies it with the lowest neume on each system.
    let lyricBaseline = -ctxt.staffInterval + ENGRAVING.lyricBaseline;
    const defaultLyricBaseline = lyricBaseline;
    const notations = score.notations.slice(line.notationsStartIndex, line.notationsStartIndex + line.numNotationsOnLine);
    // Keep Gregorio's normal baseline as a minimum, with clearance for the
    // actual note and lyric bounds (especially low ledger notes like Je(a)).
    measure.font = `${ENGRAVING.lyricSize}px ${FONT}`;
    for (const notation of notations) {
      const notes = notation.notes || [];
      const lyrics = notation.lyrics.filter((lyric: any) => lyric.text);
      if (!notes.length || (!lyrics.length && !notes.some((note: any) => note.staffPosition < -1))) continue;
      const ascent = lyrics.length
        ? Math.max(...lyrics.map((lyric: any) => measure.measureText(lyric.text).actualBoundingBoxAscent))
        : ENGRAVING.lyricSize * .7;
      lyricBaseline = Math.max(lyricBaseline, ...notes.map((note: any) => note.bounds.bottom() + ascent + 1));
    }
    const extraBelow = lyricBaseline - defaultLyricBaseline;
    const lyricShift = lyricBaseline - line.lyricLineBaseline;
    for (const notation of [line.startingClef, ...notations]) {
      for (const lyric of notation.lyrics) lyric.bounds.y += lyricShift;
    }
    if (staff === 0) {
      if (score.dropCap) score.dropCap.bounds.y = lyricBaseline;
      if (score.annotation) {
        score.annotation.bounds.y = 0;
        for (let i = 0; i < score.annotation.annotations.length; i++) {
          const annotation = score.annotation.annotations[i];
          annotation.dominantBaseline = 'alphabetic';
          annotation.bounds.y = -ctxt.staffInterval * 7 + 6 + i * 15;
        }
      }
    }
    const chordY = -ctxt.staffInterval * 7 - ENGRAVING.chordGap;
    const contentTop = Math.min(line.notationBounds.y, chordY - 18);
    const top = line.bounds.y + contentTop;
    const baseline = -contentTop;
    const height = Math.max(ENGRAVING.systemStep, lyricBaseline + 6 - contentTop);
    const svg = `<svg class="Exsurge" xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="${width}" height="${height}" viewBox="0 0 ${width} ${height}" text-rendering="geometricPrecision"><defs>${defs}</defs>${line.createSvgFragment(ctxt, top)}</svg>`;
    staves.push({ svg, width, height, advance: ENGRAVING.systemStep + extraBelow });
    for (let i = line.notationsStartIndex; i < line.notationsStartIndex + line.numNotationsOnLine; i++) {
      const notation = score.notations[i];
      for (const note of notation.notes || []) {
        const target = wanted.get(originalOffset(note.sourceIndex));
        if (!target || found.has(target.id)) continue;
        found.add(target.id);
        const shorthand = /^[a-mA-M][sv]{2}/.test(target.gabc);
        // Exsurge groups a run of inclinata, but Gregorio emits a separate
        // glyph (and hence a separate TeX hook origin) for each diamond.
        const hookX = shorthand ? notation.notes.at(-1).bounds.x
          : /^[A-M]/.test(target.gabc) ? note.bounds.x : 0;
        positions.push({ note: target.id, index: target.index, group: target.group, staff,
          x: notation.bounds.x + note.bounds.x,
          noteWidth: note.bounds.width,
          glyphX: notation.bounds.x + hookX,
          y: baseline + chordY, noteY: baseline + note.bounds.y + note.bounds.height / 2 });
      }
    }
  }
  const missing = doc.notes.filter(n => !found.has(n.id));
  if (missing.length) throw new Error(`Exsurge cannot map these individual notes: ${missing.map(n => n.id).join(', ')}. This notation is not yet supported.`);
  positions.sort((a, b) => a.index - b.index);
  // A chord hooked on the next note is measured from that note's glyph.
  for (const p of positions) {
    const { anchor, glyph } = chordAnchor(doc.notes, doc.notes[p.index]);
    if (!glyph && anchor.index !== p.index) p.glyphX = positions[anchor.index].x;
  }
  return { staves, positions, width };
}

export interface PlacedChord {
  note: string;
  staff: number;
  x: number;
  baseline: number;
  width: number;
  top: number;
  bottom: number;
}

/** Center chords on their notes, pack within neumes, and stagger group collisions.
 * Only chord overlays move. Exsurge's chant geometry is never changed by edits.
 */
export function layoutChords(doc: ChordDocument, preview: Preview, measure: TextMeasurer, recalculate = true, packGroups = true, font = CHORD_FONT): PlacedChord[] {
  measure.font = font;
  const placed: PlacedChord[] = [];
  const previousByGroup = new Map<string, PlacedChord>();
  const positions = new Map(preview.positions.map(p => [p.note, p]));
  const chords = [...doc.chords].filter(c => c.text).sort((a, b) => doc.note(a.note).index - doc.note(b.note).index);
  for (const chord of chords) {
    const pos = positions.get(chord.note);
    if (!pos) throw new Error(`No rendered position for ${chord.note}.`);
    const metrics = measure.measureText(chord.text);
    const width = Math.max(metrics.width, 2);
    const ascent = Math.max(metrics.actualBoundingBoxAscent || 7, 5);
    const descent = Math.max(metrics.actualBoundingBoxDescent || 2, 2);
    // Where TeX puts a chord with no offsets (tex/neumes-chords.tex).
    const base = pos.glyphX + (ENGRAVING.punctumWidth - width) / 2;
    // A saved chord stays where the file has it: what layout would do now is
    // its automatic part, and the rest was moved by hand.
    const saved = recalculate && chord.saved ? { x: chord.dx, y: chord.dy } : undefined;
    if (saved) chord.dx = chord.dy = 0;
    // Keep a human's manually positioned chords free from automatic repacking.
    if (recalculate) {
      if (packGroups) {
        const previous = previousByGroup.get(`${pos.staff}:${pos.group}`);
        const centeredX = pos.x + (pos.noteWidth - width) / 2;
        const packedX = previous ? Math.max(centeredX, previous.x + previous.width + 4 - chord.dx) : centeredX;
        chord.autoX = Math.round((packedX - base) * 1e6) / 1e6;
      }
      chord.autoRaise = 0;
    }
    // Files round offsets to 0.01bp; that rounding is not a manual move.
    const manual = (n: number) => Math.abs(n) < .0051 ? 0 : Math.round(n * 1e6) / 1e6;
    if (saved) chord.dx = manual(saved.x - chord.autoX);
    const x = base + chord.autoX + chord.dx;
    if (recalculate) {
      const baseline = () => pos.y - chord.dy - chord.autoRaise;
      while (placed.some(p => p.staff === pos.staff && x < p.x + p.width + 3 && x + width + 3 > p.x && baseline() - ascent < p.bottom + 3 && baseline() + descent + 3 > p.top)) chord.autoRaise += 11;
    }
    if (saved) {
      chord.dy = manual(saved.y - chord.autoRaise);
      delete chord.saved; doc.settle?.(chord);
    }
    const baseline = pos.y - chord.dy - chord.autoRaise;
    const item = { note: chord.note, staff: pos.staff, x, baseline, width, top: baseline - ascent, bottom: baseline + descent };
    placed.push(item); previousByGroup.set(`${pos.staff}:${pos.group}`, item);
  }
  return placed;
}

/** Room above a staff for chords raised over its top edge. */
export function staffPad(placed: PlacedChord[], staff: number): number {
  return Math.max(0, 8 - Math.min(8, ...placed.filter(p => p.staff === staff).map(p => p.top)));
}

/** Notes as printed lines: each line as typed, wrapped to `width`; a blank
 * line stays blank (an empty string).
 */
export function wrapNotes(text: string, measure: TextMeasurer, width: number, font = `${ENGRAVING.notesSize}px ${FONT}`): string[] {
  measure.font = font;
  const lines: string[] = [];
  for (const line of text.replace(/\r\n?/g, '\n').trim().split('\n')) {
    let current = '';
    for (const word of line.trim().split(/\s+/).filter(Boolean)) {
      const next = current ? `${current} ${word}` : word;
      if (current && measure.measureText(next).width > width) { lines.push(current); current = word; }
      else current = next;
    }
    lines.push(current);
  }
  return lines.join('') ? lines : [];
}

interface ScoreParts { width: number; height: number; body: string; blocks: { top: number; bottom: number }[] }
/** The printed sheet: headings, each staff with its chords, then the notes.
 * `blocks` are the extents which must not be split across pages.
 */
function scoreParts(doc: ScoreDocument, preview: Preview, placed: PlacedChord[], measure?: TextMeasurer): ScoreParts {
  const width = preview.width;
  const heading = doc.headers['sheet-heading'] || '';
  const title = doc.headers['sheet-title'] || doc.headers.name || 'Untitled chant';
  const subtitle = doc.headers['sheet-subtitle'] || '';
  let y = 0;
  const parts: string[] = [];
  if (heading) {
    parts.push(`<text x="${width / 2}" y="${ENGRAVING.headingSize}" text-anchor="middle" font-size="${ENGRAVING.headingSize}" font-weight="bold">${escapeXml(heading)}</text>`);
    y += 17 * 72 / 72.27;
  }
  parts.push(`<text x="${width / 2}" y="${y + ENGRAVING.titleSize}" text-anchor="middle" font-size="${ENGRAVING.titleSize}" font-style="italic" font-weight="bold">${escapeXml(title)}</text>`);
  y += 29 * 72 / 72.27;
  if (subtitle) {
    parts.push(`<text x="${width / 2}" y="${y + ENGRAVING.subtitleSize}" text-anchor="middle" font-size="${ENGRAVING.subtitleSize}" font-style="italic" font-weight="bold">${escapeXml(subtitle)}</text>`);
    y += 15 * 72 / 72.27;
  }
  const blocks = [{ top: 0, bottom: y }];
  let bottom = y;
  for (let staff = 0; staff < preview.staves.length; staff++) {
    const spec = preview.staves[staff];
    const chords = placed.filter(p => p.staff === staff);
    const pad = staffPad(placed, staff);
    const inner = spec.svg.replace(/^<svg[^>]*>/, '').replace(/<\/svg>$/, '');
    parts.push(`<g transform="translate(0,${y + pad})">${inner}${chords.map(p => `<text x="${p.x}" y="${p.baseline}" font-size="${ENGRAVING.chordSize}" font-weight="bold">${escapeXml(doc.chords.find(c => c.note === p.note)!.text)}</text>`).join('')}</g>`);
    bottom = y + spec.height + pad;
    blocks.push({ top: y, bottom });
    y += spec.advance + pad;
  }
  const notes = measure ? wrapNotes(doc.sheetNotes, measure, width) : [];
  if (notes.length) {
    let line = bottom + ENGRAVING.notesGap;
    for (const text of notes) {
      line += ENGRAVING.notesLeading;
      if (text) parts.push(`<text x="0" y="${line - ENGRAVING.notesLeading + ENGRAVING.notesSize}" font-size="${ENGRAVING.notesSize}">${escapeXml(text)}</text>`);
      blocks.push({ top: line - ENGRAVING.notesLeading, bottom: line });
    }
    bottom = line;
  }
  return { width, height: bottom + 8, body: `<g font-family="${escapeXml(FONT)}" fill="#000">${parts.join('')}</g>`, blocks };
}

export function scoreSvg(doc: ScoreDocument, preview: Preview, placed: PlacedChord[], measure?: TextMeasurer): string {
  const { width, height, body } = scoreParts(doc, preview, placed, measure);
  return `<svg class="Exsurge" xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="${width}pt" height="${height}pt" viewBox="0 0 ${width} ${height}" text-rendering="geometricPrecision"><rect width="100%" height="100%" fill="white"/>${body}</svg>`;
}

/** Letter pages with the browser's print margins, one SVG per page (units are
 * PDF points). Staves are never split, and the headings stay with the first.
 */
export function scorePages(doc: ScoreDocument, preview: Preview, placed: PlacedChord[], measure?: TextMeasurer, fileName = ''): string[] {
  const { width, body, blocks } = scoreParts(doc, preview, placed, measure);
  const { pageWidth, pageHeight, marginX, marginTop, marginBottom } = ENGRAVING;
  const room = pageHeight - marginTop - marginBottom;
  const pages: { top: number; bottom: number }[] = [];
  for (const [index, block] of blocks.entries()) {
    const page = pages.at(-1);
    // A staff's box reaches up into the previous staff's lyrics; start below them.
    if (!page) pages.push({ ...block });
    else if (index > 1 && block.bottom - page.top > room) pages.push({ top: Math.max(block.top, page.bottom), bottom: block.bottom });
    else page.bottom = block.bottom;
  }
  const stem = escapeXml(fileName.replace(/\.gabc$/i, ''));
  return pages.map(({ top, bottom }, index) => {
    const height = Math.min(room, bottom - top + 8);
    const footer = `<text x="${marginX}" y="${pageHeight - 18}" font-family="${escapeXml(FONT)}" font-size="9">${stem} (${index + 1}-${pages.length})</text>`;
    return `<svg class="Exsurge" xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="${pageWidth}pt" height="${pageHeight}pt" viewBox="0 0 ${pageWidth} ${pageHeight}" text-rendering="geometricPrecision"><rect width="100%" height="100%" fill="white"/><svg x="${marginX}" y="${marginTop}" width="${width}" height="${height}" viewBox="0 ${top} ${width} ${height}" overflow="hidden">${body}</svg>${footer}</svg>`;
  });
}
