import sys
from fontTools.ttLib import TTFont
from fontTools import subset
src, out = sys.argv[1], sys.argv[2]
probe = TTFont(src)
cmap = probe.getBestCmap()
icons = [0xF408, 0xF413, 0xF473, 0xF422]
for cp in icons + [0x2197, 0x2192]:
    print(hex(cp), cmap.get(cp))
text = list(range(0x20, 0x7F)) + list(range(0xA0, 0x180)) + [0x2013, 0x2014, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2026, 0x2192, 0x2197]
o = subset.Options()
o.flavor = "woff2"
o.layout_features = []
o.hinting = False
o.desubroutinize = True
o.name_IDs = [0, 1, 2, 13, 14]
f = subset.load_font(src, o)
s = subset.Subsetter(o)
s.populate(unicodes=[c for c in text + icons if c in cmap])
s.subset(f)
subset.save_font(f, out, o)
