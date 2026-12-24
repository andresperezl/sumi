# Writes src/text_data.blood from texts/: run from blood/sumi after editing a text.
import os
here = os.path.dirname(os.path.abspath(__file__))
def read(n): return open(os.path.join(here, 'texts', n)).read()
texts = [
    ('GUIDE_MD', 'The guide `sumi guide` prints; its `## ` headings are the topics.', read('guide.md')),
    ('ERRORS_TEXT', 'What `sumi describe --errors` prints.', read('errors.txt')),
    ('CARD_HTML', 'The live card view (`ui://sumi/card.html`).', read('card.html')),
    ('EFFECTS_JSON', 'The path effects `inkscape.effect.list` gives, and those it refuses.', read('effects.json')),
    ('REGISTRATION_ORDER', 'Command names in the order they are registered: session, gimp, inkscape, local.', read('order.txt')),
    ('COMMAND_WORDS', 'What people call each command\'s job, by command: read only by search, never shown.', read('words.txt')),
]
for _, _, t in texts: assert '"###' not in t
out = 'namespace sumi\n\n' + '\n'.join(f'/// {d}\npub const {n}: str = r###"{t}"###\n' for n, d, t in texts)
open(os.path.join(here, 'src', 'text_data.blood'), 'w').write(out)
