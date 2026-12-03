"""Developer asset export. Runtime and regular builds use the checked-in PNG/ICO files."""
import io
import struct
from pathlib import Path
from PIL import Image
from PySide6.QtCore import Qt,QRectF
from PySide6.QtGui import QImage,QPainter
from PySide6.QtSvg import QSvgRenderer

ROOT=Path(__file__).resolve().parents[1]
SIZES=(16,20,24,28,32,40,48,56,64,72,80,96,128,192,256)
renderer=QSvgRenderer(str(ROOT/'assets/cursortrail-logo.svg'))
assert renderer.isValid()
def render(size):
    # Rasterize the vector separately for every target size, then antialias in
    # premultiplied alpha. Never bilinearly shrink an already-small bitmap.
    q=QImage(size*4,size*4,QImage.Format.Format_ARGB32_Premultiplied)
    q.fill(Qt.GlobalColor.transparent)
    p=QPainter(q);renderer.render(p,QRectF(0,0,size*4,size*4));p.end()
    q=q.convertToFormat(QImage.Format.Format_RGBA8888)
    return Image.frombytes('RGBA',(q.width(),q.height()),bytes(q.bits())).resize((size,size),Image.Resampling.LANCZOS)
frames={size:render(size) for size in SIZES}
render(1024).save(ROOT/'assets/cursortrail-logo-ios.png')
icons=ROOT/'assets/icons';icons.mkdir(exist_ok=True)
for size,im in frames.items():im.save(icons/f'{size}.png')
frames[256].save(ROOT/'assets/cursortrail-logo-ios-256.png')
payloads=[]
for size,im in frames.items():
    data=io.BytesIO();im.save(data,format='PNG');payloads.append((size,data.getvalue()))
offset=6+16*len(payloads);directory=bytearray(struct.pack('<HHH',0,1,len(payloads)));body=bytearray()
for size,data in payloads:
    directory.extend(struct.pack('<BBBBHHII',0 if size==256 else size,0 if size==256 else size,0,0,1,32,len(data),offset))
    body.extend(data);offset+=len(data)
(ROOT/'icon.ico').write_bytes(directory+body)
print('Exported',len(frames),'native icon sizes from SVG')
