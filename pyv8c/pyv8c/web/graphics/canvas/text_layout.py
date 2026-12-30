"""Shaping analysis shared by Canvas text metrics and ``ShapedText``.

HarfBuzz provides glyphs and ink; this module arranges them the way Blink's
``ShapedText`` reads them: UTF-16 character ranges, visual runs, minimal glyph
clusters, caret positions and glyph ink bounds.
"""

import math
import struct
import unicodedata

from ....foundation import text as text_engine
from ...dom import font_measurement

__all__ = ["TextLayout", "layout_text", "f32", "glyph_rect", "glyph_advance_raw",
           "hanging_baseline", "normalized_typo_metrics", "face_metrics"]


def f32(value):
    return struct.unpack("f", struct.pack("f", float(value)))[0]


def glyph_rect(left, top, right, bottom):
    """Blink's ``gfx::BoundingRect`` for one glyph's path bounds."""
    left, right = min(left, right), max(left, right)
    top, bottom = min(top, bottom), max(top, bottom)
    width = f32(right - left)
    if f32(left + width) != right:
        bits = struct.unpack("I", struct.pack("f", width))[0]
        bits += 1 if width >= 0 else -1
        width = struct.unpack("f", struct.pack("I", bits))[0]
    height = f32(bottom - top)
    if f32(top + height) != bottom:
        bits = struct.unpack("I", struct.pack("f", height))[0]
        bits += 1 if height >= 0 else -1
        height = struct.unpack("f", struct.pack("I", bits))[0]
    return left, top, width, height


def glyph_advance_raw(advance):
    """HarfBuzz's 16.16 advance from Skia's float width, as Blink sees it."""
    return int(f32(f32(advance) * 65536.0))


def hanging_baseline(ascent):
    return f32(float(ascent) * 0.8)


def _layout_unit(value):
    return math.floor(float(value) * 64.0 + 0.5) / 64.0


def _face_typo(path, index, size, ascent, descent):
    """``(typo_ascent, typo_descent)`` normalized to the em size, like Blink."""
    face = text_engine._face(path, index) if path else None
    typo_ascent = typo_descent = 0.0
    if face is not None:
        os2 = text_engine._table(face, "OS/2")
        if len(os2) >= 72:
            raw_ascent, raw_descent = struct.unpack_from(">hh", os2, 68)
            typo_ascent = float(raw_ascent)
            typo_descent = -float(raw_descent)
    if typo_ascent <= 0:
        typo_ascent, typo_descent = float(ascent), float(descent)
    height = typo_ascent + typo_descent
    if height <= 0:
        return 0.0, 0.0
    em_height = float(size)
    normalized_ascent = _layout_unit(typo_ascent * em_height / height)
    normalized_descent = _layout_unit(em_height) - normalized_ascent
    return normalized_ascent, normalized_descent


def face_metrics(face, size):
    """Rounded font metrics for one resolved face at *size*."""
    if face is None:
        return text_engine.FontMetrics(0.0, 0.0)
    return text_engine.metrics(face[0], index=face[1], size=size)


class _Glyph:
    __slots__ = ("glyph", "face", "cluster_cp", "cluster_start", "cluster_end",
                 "advance", "advance_raw", "offset", "extent", "pen_raw", "pen_float")

    def __init__(self, glyph, face, cluster_cp, advance, offset, extent,
                 pen_raw, pen_float):
        self.glyph = glyph
        self.face = face
        self.cluster_cp = cluster_cp
        self.cluster_start = 0
        self.cluster_end = 0
        self.advance = advance
        self.advance_raw = glyph_advance_raw(advance)
        self.offset = offset
        self.extent = extent
        self.pen_raw = pen_raw
        self.pen_float = pen_float


class _Cluster:
    __slots__ = ("start", "end", "x", "width", "face", "glyphs")

    def __init__(self, start, end, x, width, face, glyphs):
        self.start = start
        self.end = end
        self.x = x
        self.width = width
        self.face = face
        self.glyphs = glyphs


class _Run:
    __slots__ = ("start", "end", "x", "width", "direction", "clusters", "glyphs")

    def __init__(self, start, end, x, width, direction, clusters, glyphs):
        self.start = start
        self.end = end
        self.x = x
        self.width = width
        self.direction = direction
        self.clusters = clusters
        self.glyphs = glyphs

    def cluster_at(self, local):
        """The cluster whose logical range contains *local*, or ``None``."""
        for cluster in self.clusters:
            if cluster.start <= local < cluster.end:
                return cluster
        return None

    def caret_position(self, local, to_end):
        """Blink's ``XPositionForOffset`` in run-local UTF-16 offsets."""
        length = self.end - self.start
        if not self.clusters:
            return 0.0 if self.direction == "rtl" else self.width
        if local >= length:
            return 0.0 if self.direction == "rtl" else self.width
        cluster = None
        for item in self.clusters:
            if item.start - self.start <= local < item.end - self.start:
                cluster = item
                break
        if cluster is None:
            return self.width if self.direction == "ltr" else 0.0
        left = cluster.x - self.x
        at_start = local == cluster.start - self.start
        if self.direction == "rtl":
            if at_start:
                return left + cluster.width
            return left if to_end else left + cluster.width
        if at_start:
            return left
        return left + cluster.width if to_end else left

    def hit_test(self, x):
        """Blink's ``CaretOffsetForHitTest`` as a run-local character offset."""
        if not self.clusters:
            return 0
        if x <= 0.0:
            return 0 if self.direction == "ltr" else self.end - self.start
        ordered = self.clusters if self.direction == "ltr" else list(reversed(self.clusters))
        for index, cluster in enumerate(ordered):
            origin = cluster.x - self.x
            if x <= origin + cluster.width or index == len(ordered) - 1:
                if self.direction == "rtl":
                    left = cluster.end - self.start
                    right = cluster.start - self.start
                else:
                    left = cluster.start - self.start
                    right = cluster.end - self.start
                return left if x - origin <= cluster.width / 2.0 else right
        return self.end - self.start if self.direction == "ltr" else 0


def _utf16_offsets(text):
    offsets = [0] * (len(text) + 1)
    total = 0
    for index, character in enumerate(text):
        total += len(character.encode("utf-16-le", "surrogatepass")) // 2
        offsets[index + 1] = total
    return offsets


def _character_direction(character):
    return unicodedata.bidirectional(character)


def _bidi_pieces(text, base_direction):
    """Logical ``(start, end, level)`` pieces for a paragraph direction.

    A compact UAX #9 resolution for the Canvas text runs: strong L/R/AL
    characters, numbers and neutrals take the levels the visual reordering
    needs, with the paragraph level coming from the context direction.
    """
    base = 1 if base_direction == "rtl" else 0
    types = [unicodedata.bidirectional(ch) for ch in text]
    for index, kind in enumerate(types):
        if kind in ("NSM", "BN"):
            types[index] = (types[index - 1]
                            if index and types[index - 1] not in ("NSM", "BN")
                            else "ON")
    levels = [None] * len(text)
    for index, kind in enumerate(types):
        if kind == "L":
            levels[index] = 0 if base == 0 else 2
        elif kind in ("R", "AL"):
            levels[index] = 1
        elif kind in ("EN", "AN"):
            levels[index] = 0 if base == 0 else 2
        elif kind in ("WS", "ON", "S", "B", "ES", "ET", "CS", "LRI", "RLI",
                      "FSI", "PDI"):
            levels[index] = None
        else:
            levels[index] = 0 if base == 0 else 2

    index = 0
    while index < len(text):
        if levels[index] is not None:
            index += 1
            continue
        start = index
        while index < len(text) and levels[index] is None:
            index += 1
        previous = levels[start - 1] if start > 0 else None
        following = levels[index] if index < len(text) else None
        if previous is not None and following is not None:
            previous_dir = previous % 2
            following_dir = following % 2
            if previous_dir == following_dir:
                resolved = (1 if previous_dir else (0 if base == 0 else 2))
            else:
                resolved = base
        else:
            resolved = base
        for position in range(start, index):
            levels[position] = resolved

    pieces = []
    start = 0
    while start < len(text):
        end = start + 1
        while end < len(text) and levels[end] == levels[start]:
            end += 1
        pieces.append((start, end, levels[start]))
        start = end
    return pieces


def _reorder_visual(pieces):
    """UAX #9 L2 visual reordering of logical pieces."""
    result = list(pieces)
    if not result:
        return result
    highest = max(level for _start, _end, level in result)
    for threshold in range(highest, 0, -1):
        index = 0
        while index < len(result):
            if result[index][2] < threshold:
                index += 1
                continue
            start = index
            while index < len(result) and result[index][2] >= threshold:
                index += 1
            result[start:index] = reversed(result[start:index])
    return result


class TextLayout:
    """The shaping of one string under one canvas font and text style."""

    def __init__(self, text, style, environment, size, *, align="start",
                 baseline="alphabetic", direction="ltr"):
        self.text = text
        self.style = style
        self.environment = environment
        self.size = size
        self.align = align
        self.baseline = baseline
        self.base_direction = direction
        self.run = None
        self.record = None
        self.glyphs = []
        self.runs = []
        self.clusters = []
        self.primary_face = None
        self.width = 0.0
        self.text_align_dx = 0.0
        self.baseline_y = 0.0
        self.font_ascent = 0.0
        self.font_descent = 0.0
        self.hanging_baseline = 0.0
        self.alphabetic_baseline = 0.0
        self.ideographic_baseline = 0.0
        self.em_ascent = 0.0
        self.em_descent = 0.0
        self.glyph_bounds = (0.0, 0.0, 0.0, 0.0)
        self._analyze()

    # --- construction -----------------------------------------------------------

    def _analyze(self):
        from ...dom import font_measurement as fm
        size = self.size
        _run_all, record = fm._shaped(self.text, self.style, self.environment, size=size)
        self.run, self.record = _run_all, record
        found = fm._font_metrics(self.style, self.environment, size=size)
        if found is not None:
            self.font_ascent = f32(found.ascent)
            self.font_descent = f32(found.descent)
            self.hanging_baseline = hanging_baseline(found.ascent)
            self.ideographic_baseline = (
                f32(found.ideographic_baseline) if found.ideographic_baseline is not None
                else -self.font_descent)
        primary = None
        if _run_all is not None and _run_all.faces:
            primary = _run_all.faces[0]
        elif record is not None:
            path = fm._face_path(record)
            if path:
                primary = (str(path), int(getattr(record, "index", 0)))
        self.primary_face = primary
        if primary is not None:
            ascent, descent = _face_typo(primary[0], primary[1], size,
                                         self.font_ascent, self.font_descent)
            self.em_ascent, self.em_descent = ascent, descent
        else:
            self.em_ascent, self.em_descent = self.font_ascent, self.font_descent

        self.baseline_y = self._baseline_delta()
        self.alphabetic_baseline = f32(0.0 - self.baseline_y)

        if not self.text:
            self.width = f32(0.0)
            self._update_align()
            return

        offsets = _utf16_offsets(self.text)
        glyphs = []
        runs = []
        all_clusters = []
        pen_raw = 0
        pen_float = 0.0

        pieces = _reorder_visual(_bidi_pieces(self.text, self.base_direction))
        for piece_start, piece_end, level in pieces:
            slice_text = self.text[piece_start:piece_end]
            if not slice_text:
                continue
            shaped, _piece_record = fm._shaped(slice_text, self.style,
                                               self.environment, size=size)
            if shaped is None or not shaped.glyphs:
                continue
            direction = "rtl" if level % 2 else "ltr"
            glyph_count = len(shaped.glyphs)
            faces = shaped.faces or ((primary or ("", 0)),)
            faces_at = [faces[0]] * glyph_count
            if shaped.face_spans:
                for glyph_start, glyph_end, face in shaped.face_spans:
                    for index in range(max(0, glyph_start),
                                       min(glyph_count, glyph_end)):
                        faces_at[index] = face
            elif primary is not None:
                faces_at = [primary] * glyph_count

            chunk_glyphs = []
            for index in range(glyph_count):
                advance = shaped.advances[index] if index < len(shaped.advances) else 0.0
                offset = shaped.offsets[index] if index < len(shaped.offsets) else (0.0, 0.0)
                extent = (shaped.extents[index] if index < len(shaped.extents)
                          else (0.0, 0.0, 0.0, 0.0))
                cluster_cp = (shaped.clusters[index] if index < len(shaped.clusters)
                              else piece_start - piece_start)
                glyph = _Glyph(shaped.glyphs[index], faces_at[index],
                               piece_start + cluster_cp, advance, offset, extent,
                               pen_raw, pen_float)
                chunk_glyphs.append(glyph)
                glyphs.append(glyph)
                pen_raw += glyph.advance_raw
                pen_float += advance

            spans = list(shaped.face_spans) or [(0, glyph_count,
                                                 primary or faces[0])]
            span_infos = []
            for glyph_start, glyph_end, face in spans:
                glyph_start = max(0, min(glyph_count, glyph_start))
                glyph_end = max(glyph_start, min(glyph_count, glyph_end))
                if glyph_start == glyph_end:
                    continue
                span_glyphs = chunk_glyphs[glyph_start:glyph_end]
                min_cp = min(g.cluster_cp for g in span_glyphs)
                span_infos.append((glyph_start, glyph_end, face, min_cp, span_glyphs))
            span_infos.sort(key=lambda item: item[3])

            for position, (glyph_start, glyph_end, face, min_cp, span_glyphs) in enumerate(span_infos):
                next_cp = (span_infos[position + 1][3]
                           if position + 1 < len(span_infos) else piece_end)
                char_end_cp = max(next_cp, min_cp + 1)
                char_end_cp = min(char_end_cp, piece_end)
                unique_cps = sorted({g.cluster_cp for g in span_glyphs})
                clusters = []
                for cp_index, cp in enumerate(unique_cps):
                    end_cp = (unique_cps[cp_index + 1]
                              if cp_index + 1 < len(unique_cps) else char_end_cp)
                    if end_cp <= cp:
                        end_cp = cp + 1
                    end_cp = min(end_cp, len(self.text))
                    cluster_glyphs = [g for g in span_glyphs if g.cluster_cp == cp]
                    for g in cluster_glyphs:
                        g.cluster_start = offsets[cp]
                        g.cluster_end = offsets[end_cp]
                    x = f32(min(g.pen_raw for g in cluster_glyphs) / 65536.0)
                    raw_width = sum(g.advance_raw for g in cluster_glyphs)
                    width = f32(raw_width / 65536.0)
                    cluster_face = cluster_glyphs[0].face if cluster_glyphs else face
                    cluster = _Cluster(offsets[cp], offsets[end_cp], x, width,
                                       cluster_face, cluster_glyphs)
                    clusters.append(cluster)
                start_u16 = offsets[min_cp]
                end_u16 = offsets[min(char_end_cp, len(self.text))]
                first_pen_raw = (min(g.pen_raw for g in span_glyphs)
                                 if direction == "rtl" else span_glyphs[0].pen_raw)
                run = _Run(start_u16, end_u16, f32(first_pen_raw / 65536.0),
                           f32(sum(g.advance_raw for g in span_glyphs) / 65536.0),
                           direction, clusters, span_glyphs)
                runs.append(run)
                all_clusters.extend(clusters)

        self.glyphs = glyphs
        if not runs and self.text:
            self.width = f32(fm.text_width(self.text, self.style,
                                           self.environment, size=size))
        else:
            self.width = f32(max(pen_raw, 0) / 65536.0)
        runs.sort(key=lambda item: item.x)
        self.runs = runs
        self.clusters = all_clusters
        self.glyph_bounds = self._compute_bounds(None, None)
        self._update_align()

    def baseline_offset(self, baseline):
        """Blink's ``GetFontBaseline``: the alphabetic baseline offset of *baseline*."""
        if baseline == "top":
            return self.em_ascent
        if baseline == "hanging":
            return self.hanging_baseline
        if baseline == "ideographic":
            return self.ideographic_baseline
        if baseline == "bottom":
            return -self.em_descent
        if baseline == "middle":
            return f32((self.em_ascent - self.em_descent) / 2.0)
        return 0.0

    def _baseline_delta(self):
        return self.baseline_offset(self.baseline)

    def _update_align(self):
        align = self.align
        if align == "center":
            self.text_align_dx = f32(self.width / 2.0)
            self.context_align = "center"
        elif (align == "right"
              or (align == "start" and self.base_direction == "rtl")
              or (align == "end" and self.base_direction != "rtl")):
            self.text_align_dx = self.width
            self.context_align = "right"
        else:
            self.text_align_dx = 0.0
            self.context_align = "left"

    # --- geometry ---------------------------------------------------------------

    def _ink_box(self, glyph):
        left, top, right, bottom = glyph.extent
        if glyph.face is not None and glyph.glyph:
            bitmap = text_engine.bitmap_glyph_extent(
                glyph.face[0], glyph.face[1], self.size, glyph.glyph, glyph.advance)
            if bitmap is not None:
                bearing_x, bearing_y, width, height = bitmap
                left = f32(bearing_x)
                top = f32(-bearing_y)
                right = f32(bearing_x + width)
                bottom = f32(-(bearing_y + height))
        left, top, right, bottom = f32(left), f32(top), f32(right), f32(bottom)
        if right == left or bottom == top:
            return None
        left, top, width, height = glyph_rect(left, top, right, bottom)
        x = f32(left + f32(glyph.pen_raw / 65536.0))
        x = f32(x + f32(glyph.offset[0]))
        y = f32(top - f32(glyph.offset[1]))
        right_edge = f32(x + width)
        bottom_edge = f32(y + height)
        return x, y, right_edge, bottom_edge

    def _compute_bounds(self, start, end, run=None):
        """Glyph ink bounds as ``RectF (x, y, width, height)``.

        With *start* and *end* both ``None`` the whole text is measured.
        """
        min_x = max_x = min_y = max_y = 0.0
        have_ink = False
        for candidate in ([run] if run is not None else self.runs):
            if candidate is None:
                continue
            for glyph in candidate.glyphs:
                if start is not None:
                    local_start = glyph.cluster_start - candidate.start
                    local_end = glyph.cluster_end - candidate.start
                    from_local = max(0, start - candidate.start)
                    to_local = min(candidate.end - candidate.start, end - candidate.start)
                    if not (from_local <= local_start < to_local):
                        continue
                box = self._ink_box(glyph)
                if box is None:
                    continue
                x, y, right_edge, bottom_edge = box
                if not have_ink:
                    min_x, max_x, min_y, max_y = x, right_edge, y, bottom_edge
                    have_ink = True
                else:
                    min_x = min(min_x, x)
                    max_x = max(max_x, right_edge)
                    min_y = min(min_y, y)
                    max_y = max(max_y, bottom_edge)
        if not have_ink:
            return (0.0, 0.0, 0.0, 0.0)
        width = f32(max_x - min_x)
        height = f32(max_y - min_y)
        return (min_x, min_y, width, height)

    def glyph_metrics(self):
        ascent = self.font_ascent
        descent = self.font_descent
        baseline_y = self.baseline_y
        x, y, width, height = self.glyph_bounds
        return {
            "width": f32(self.width),
            "actual_left": f32(-x + self.text_align_dx),
            "actual_right": f32(f32(x + width) - self.text_align_dx),
            "actual_ascent": f32(-y - baseline_y),
            "actual_descent": f32(f32(y + height) + baseline_y),
            "font_ascent": f32(ascent - baseline_y),
            "font_descent": f32(descent + baseline_y),
            "hanging": f32(self.hanging_baseline - baseline_y),
            "alphabetic": f32(self.alphabetic_baseline),
            "ideographic": f32(self.ideographic_baseline - baseline_y),
            "em_ascent": f32(self.em_ascent - baseline_y),
            "em_descent": f32(self.em_descent + baseline_y),
        }

    def range_metrics(self, start, end, run_x, run_width, face):
        effective = face if face is not None else self.primary_face
        found = face_metrics(effective, self.size)
        ascent = f32(found.ascent)
        descent = f32(found.descent)
        ideographic = (f32(found.ideographic_baseline)
                       if found.ideographic_baseline is not None else -descent)
        typo_ascent, typo_descent = _face_typo(
            effective[0] if effective else None, effective[1] if effective else 0,
            self.size, ascent, descent)
        baseline_y = self.baseline_y
        gx, gy, gw, gh = self._compute_bounds(start, end, run=None)
        offset_x = -(run_x + self.text_align_dx)
        gx = f32(gx + offset_x)
        return {
            "width": f32(run_width),
            "actual_left": f32(-gx),
            "actual_right": f32(f32(gx + gw)),
            "actual_ascent": f32(-gy - baseline_y),
            "actual_descent": f32(f32(gy + gh) + baseline_y),
            "font_ascent": f32(ascent - baseline_y),
            "font_descent": f32(descent + baseline_y),
            "hanging": f32(hanging_baseline(ascent) - baseline_y),
            "alphabetic": f32(0.0 - baseline_y),
            "ideographic": f32(ideographic - baseline_y),
            "em_ascent": f32(typo_ascent - baseline_y),
            "em_descent": f32(typo_descent + baseline_y),
        }

    def range_bounds(self, start, end):
        return self._compute_bounds(start, end, run=None)

    def clusters_in_range(self, start, end):
        result = []
        for run in self.runs:
            if run.end <= start or run.start >= end:
                continue
            local_from = max(0, start - run.start)
            local_to = min(run.end - run.start, end - run.start)
            for cluster in run.clusters:
                local_start = cluster.start - run.start
                local_end = cluster.end - run.start
                if local_end <= local_from or local_start >= local_to:
                    continue
                result.append((run, cluster))
        return result

    def glyph_runs(self):
        result = []

        def append_or_merge(segment):
            if result:
                previous = result[-1]
                if previous[4] == segment[4] and previous[5] == segment[5]:
                    if segment[4] == "ltr" and previous[1] == segment[0]:
                        previous[1] = segment[1]
                        previous[3] = f32(previous[3] + segment[3])
                        return
                    if segment[4] == "rtl" and segment[1] == previous[0]:
                        previous[0] = segment[0]
                        previous[3] = f32(previous[3] + segment[3])
                        return
            result.append(segment)

        for run in self.runs:
            no_fallback = (self.primary_face is not None
                           and all(glyph.face == self.primary_face for glyph in run.glyphs))
            if no_fallback:
                append_or_merge([run.start, run.end, run.x, run.width,
                                 run.direction, self.primary_face])
                continue
            clusters = list(run.clusters)
            if run.direction == "rtl":
                clusters.reverse()
            for cluster in clusters:
                append_or_merge([cluster.start, cluster.end, cluster.x, cluster.width,
                                 run.direction, cluster.face or self.primary_face])
        return [[start, end, f32(x - self.text_align_dx), width, direction, face]
                for start, end, x, width, direction, face in result]

    def advance_to_position(self, x):
        if not self.runs:
            return 0
        target = f32(self.text_align_dx + x)
        if target <= 0.0:
            target = 0.0
        if target >= self.width:
            target = self.width
        for index in range(len(self.runs) - 1, -1, -1):
            run = self.runs[index]
            if run.x <= target:
                run_x = target - run.x
                run_offset = run.hit_test(run_x)
                if self.base_direction != run.direction:
                    return self._correct_mixed_bidi(index, run, run_offset)
                return run.start + run_offset
        return 0

    def _correct_mixed_bidi(self, index, run, run_offset):
        count = run.end - run.start
        if self.base_direction == "rtl":
            if run_offset == 0:
                if index > 0:
                    next_run = self.runs[index - 1]
                    if next_run.direction == "rtl":
                        return next_run.start
            elif run_offset == count:
                if index < len(self.runs) - 1:
                    right_run = self.runs[index + 1]
                    if right_run.direction == "rtl":
                        return right_run.end
        else:
            if run_offset == 0:
                if index < len(self.runs) - 1:
                    previous_run = self.runs[index + 1]
                    if previous_run.direction == "ltr":
                        return previous_run.start
            elif run_offset == count:
                if index > 0:
                    next_run = self.runs[index - 1]
                    if next_run.direction == "ltr":
                        return next_run.end
        return run.start + run_offset

    def position_to_advance(self, position):
        total = len(self.text.encode("utf-16-le", "surrogatepass")) // 2
        at_text_end = position == total
        for run in self.runs:
            if position < run.start or position > run.end:
                continue
            if position == run.end and not at_text_end:
                continue
            local = position - run.start
            to_end = not (position < run.end)
            x = run.caret_position(local, to_end) + run.x
            return f32(x - self.text_align_dx)
        return f32(-self.text_align_dx)


def layout_text(text, style, environment, size, *, align="start",
                baseline="alphabetic", direction="ltr"):
    return TextLayout(text, style, environment, size, align=align,
                      baseline=baseline, direction=direction)
