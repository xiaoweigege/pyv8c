"""SVG text uses the font shaper and preserves the native SVG geometry interfaces."""
import pytest
import sys

pytest.importorskip('pyv8c.pyv8')


@pytest.mark.skipif(sys.platform != 'win32', reason='Chrome Windows Arial metrics')
async def test_svg_parser_text_metrics_match_chrome_on_windows_arial(page):
    await page.set_content('''<svg width="600" height="400"><g>
      <text x="10" y="200" style="font:150px Arial">H</text></g></svg>''', url='https://text.test/')
    assert page.evaluate('''(() => {
      const t=document.querySelector('text'), rect=r=>[r.x,r.y,r.width,r.height];
      return [t instanceof SVGTextElement,t.namespaceURI,t.getComputedTextLength(),
              rect(t.getBBox()),rect(t.getExtentOfChar(0)),rect(t.parentNode.getBBox()),
              [t.getStartPositionOfChar(0).x,t.getEndPositionOfChar(0).x]];
    })()''') == [True, 'http://www.w3.org/2000/svg', 108.328125,
                [10,64,108.328125,168], [10,64,108.328125,168],
                [10,64,108.328125,168], [10,118.328125]]


async def test_svg_char_extent_uses_a_local_face_when_the_profile_font_file_is_absent(page):
    """A Windows catalog family with no file here must still measure.

    The packaged profile names Segoe UI. macOS has the record and not the file,
    so shaping falls back to one local face. The extent is that face's box.
    """
    await page.set_content(
        '<svg><text y="20" style="font: 16px \'Segoe UI\'">H</text></svg>',
        url='https://text.test/')
    extent = page.evaluate('''(() => {
      const rect = document.querySelector('text').getExtentOfChar(0);
      return [rect.width, rect.height];
    })()''')
    assert extent[0] > 0
    assert extent[1] > 0


async def test_svg_text_invalid_character_throws_and_removed_text_has_no_layout(page):
    await page.set_content('<svg><text style="font:20px Arial">Hi</text></svg>',url='https://text.test/')
    assert page.evaluate('''(() => {
      const t=document.querySelector('text'); let error;
      try{t.getExtentOfChar(2)}catch(e){error=e.name}
      const full=t.getComputedTextLength(), whole=t.getSubStringLength(0,2);
      t.remove();return [error,whole===full,t.getComputedTextLength(),t.getNumberOfChars()];
    })()''') == ['IndexSizeError',True,0,0]


async def test_font_shorthand_cascades_into_svg_and_html_longhands(page):
    await page.set_content('''<style>.sample {font:italic 24px/30px Arial} .sample {font-size:30px}</style>
      <div class="sample">H</div><svg><text class="sample">H</text></svg>''',url='https://text.test/')
    assert page.evaluate('''[...document.querySelectorAll('.sample')].map(e=>{
      const s=getComputedStyle(e);return [s.fontSize,s.fontFamily,s.fontStyle,s.lineHeight];
    })''') == [['30px','Arial','italic','30px']]*2


@pytest.mark.skipif(sys.platform != 'darwin',
                    reason='Chrome macOS Songti SC and PingFang SC metrics')
async def test_svg_scaled_text_geometry_matches_chrome_on_macos():
    from pyv8c.async_api import Browser
    from pyv8c.foundation import profile_path

    async with Browser(environment=profile_path('darwin'), cache=False,
                       stub_logging='off') as browser:
        page = (await browser.new_profile_async()).new_page()
        await page.set_content('''<svg><g id="g">
          <text id="emoji" x="32" y="32" style="height:auto;transform:scale(1.0009980201721191);">😀</text>
          <text id="hex" x="32" y="32" style="height:auto;transform:scale(1.0009980201721191);font:italic 150px serif">dc7c811b9561739d9b75bb3e9e1715970a868834e62251b0b9ca02e74d0f42c9</text>
        </g></svg>''', url='https://text.test/')
        assert page.evaluate('''(() => {
      const e=document.getElementById('emoji'), h=document.getElementById('hex'),
            g=document.getElementById('g'), box=r=>[r.x,r.y,r.width,r.height],
            point=p=>[p.x,p.y];
          return [e.getComputedTextLength(),box(e.getExtentOfChar(0)),box(e.getBBox()),
                  h.getComputedTextLength(),box(h.getBBox()),
                  [box(h.getExtentOfChar(0)),box(h.getExtentOfChar(1)),box(h.getExtentOfChar(63))],
                  [point(h.getStartPositionOfChar(0)),point(h.getStartPositionOfChar(63)),
                   point(h.getEndPositionOfChar(0)),point(h.getEndPositionOfChar(63))],
                  h.getSubStringLength(0,2),h.getSubStringLength(63,1),box(g.getBBox())];
        })()''') == [
            15.984047889709473,
            [32, 15.016949653625488, 15.984047889709473, 22.477567672729492],
            [31.500499725341797, 15.016949653625488, 17.48255157470703, 22.477567672729492],
            4501.51513671875,
            [32, -126.84147644042969, 4513.396484375, 209.79063415527344],
            [[32, -126.84147644042969, 77.10273742675781, 209.79063415527344],
             [109.09493255615234, -126.84147644042969, 61.805503845214844, 209.79063415527344],
             [4463.15576171875, -126.84147644042969, 70.35946655273438, 209.79063415527344]],
            [[32, 32], [4463.15576171875, 32], [109.10273742675781, 32], [4533.51513671875, 32]],
            138.9004364013672, 70.35946655273438,
            [31.531938552856445, -126.96806335449219, 4518.4013671875, 210],
        ]
