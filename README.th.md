<div align="center">
  <img src="ui/assets/rust-space.png" alt="Rust Space" width="72" />
  <h1>Rust Space for Windows</h1>
  <p><strong>พื้นที่ทำงานและแผงรวม Desktop แบบเนทีฟสำหรับ Windows สร้างด้วย Rust และ Slint</strong></p>

  <p>
    <a href="https://github.com/Aekkalak667/rust-space/actions/workflows/ci.yml"><img src="https://github.com/Aekkalak667/rust-space/actions/workflows/ci.yml/badge.svg" alt="CI" /></a>
    <a href="https://github.com/Aekkalak667/rust-space/releases/latest"><img src="https://img.shields.io/github/v/release/Aekkalak667/rust-space" alt="Latest Release" /></a>
    <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue.svg" alt="MIT License" /></a>
    <img src="https://img.shields.io/badge/platform-Windows%20x64-0078D6.svg" alt="Platform Windows x64" />
    <img src="https://img.shields.io/badge/rust-1.95%2B-orange.svg" alt="Rust 1.95+" />
  </p>

  <p><a href="README.md">English</a> · <strong>ภาษาไทย</strong></p>
</div>

---

## ภาพรวมและจุดเด่นของ Rust Space

**Rust Space** เปลี่ยนหน้าจอ Desktop ของ Windows ให้เป็นพื้นที่ทำงานกลางจอที่สะอาด เร็ว และควบคุมได้ทั้งคีย์บอร์ดและเมาส์ เรียกเปิดได้ทันทีด้วย `Ctrl+Alt+Space` หรือจากไอคอนใน System Tray โดยอ่านไฟล์ โฟลเดอร์ ช็อตคัต และไอคอนระบบจาก Windows Desktop Shell จริงๆ โดยไม่ย้ายตำแหน่งไฟล์ต้นฉบับบนดิสก์

พัฒนาด้วย **Rust**, **Slint** และ **Win32 Shell APIs** แบบเนทีฟ ทำงานด้วยโหมด **Ghost Mode** ขณะพักอยู่ใน System Tray (ใช้ RAM เพียง ~0.4–2 MB, GPU 0 MB, CPU ~0% พร้อมระบบปิดพักโปรเซส UI อัตโนมัติหลังซ่อน 90 วินาที) พร้อมความสามารถแทนที่หน้าจอ Desktop หลักได้อย่างครบถ้วน ทั้งคลิปบอร์ดร่วมกับ Windows Explorer, Drag & Drop สองทาง, เมนูคลิกขวาเนทีฟ `IContextMenu`, การ์ดพรีวิวรูปภาพ, การจัดหมวดหมู่อัจฉริยะ และการซ่อนไอคอนหน้าจอ Windows อัตโนมัติอย่างปลอดภัย

---

## ความสามารถหลัก

### โหมดใช้งานแทนหน้าจอ Desktop หลัก (Primary Desktop Replacement Mode)
- **เลือกและเปิดที่คุ้นเคย**: คลิกเดียวเพื่อเลือก (`Ctrl+คลิก` เพื่อเลือกหลายรายการ) และดับเบิลคลิกเพื่อเปิด (สลับเป็นคลิกเดียวเปิดได้ในหน้าตั้งค่า)
- **จัดการไฟล์ครบในแผงเดียว**: กด `F2` เพื่อเปลี่ยนชื่อ, `Delete` ลบลงถังขยะ, `Shift+Delete` ลบถาวรพร้อมหน้าต่างยืนยัน, สร้าง **โฟลเดอร์ใหม่** (`Ctrl+Shift+N`) หรือ **ไฟล์ใหม่** และรันด้วยสิทธิ์ผู้ดูแล (`Ctrl+Shift+Enter`)
- **คลิปบอร์ดเชื่อมต่อ Windows Explorer โดยตรง**: ใช้ `Ctrl+C`, `Ctrl+X` และ `Ctrl+V` คัดลอก ตัด และวางไฟล์ข้ามไปมาระหว่าง Rust Space กับ Windows Explorer ได้ทันที
- **Drag & Drop ทั้งสองทาง**: ลากรายการจากแผงออกไปวางใน Windows Explorer หรือแอปอื่น และลากไฟล์จากภายนอกเข้ามาวางบนแผงเพื่อคัดลอกลง Desktop (หากเปิดหมวดจัดเองอยู่ ระบบจะเพิ่มเข้าหมวดนั้นให้อัตโนมัติ)
- **Live Sync อัตโนมัติ**: อัปเดตรายการในแผงทันทีเมื่อมีการเพิ่ม แก้ไข หรือลบไฟล์บน Desktop
- **ซ่อนไอคอนหน้าจอ Windows อย่างปลอดภัย**: เลือกซ่อนไอคอนบนหน้าจอ Windows ขณะที่ Rust Space ทำงานอยู่เพื่อหน้าจอที่โล่งสะอาด โดยระบบจะคืนค่าไอคอนให้อัตโนมัติเมื่อปิดแอป กู้คืนเมื่อเกิดข้อผิดพลาด หรือถอนการติดตั้ง และสลับเปิด/ปิดได้ทันทีจากเมนู System Tray

### เมนูคลิกขวาแบบไฮบริด + เมนูเนทีฟ Windows (`IContextMenu`)
- **เมนูจัดการไฟล์ในตัวที่รวดเร็ว**: คลิกขวาที่รายการเพื่อเปิด, เปลี่ยนชื่อ, คัดลอก, ตัด, ลบ, เปิดโฟลเดอร์ที่เก็บ, คัดลอกเส้นทาง, เพิ่ม/ย้าย/นำออกจากหมวด, สลับโหมดลดพื้นขาวของไอคอน, เปิดหน้าต่างคุณสมบัติ Windows หรือเปิด **เมนู Windows เพิ่มเติม**
- **เมนู Windows Shell แท้**: เรียกเมนูคลิกขวาเนทีฟของ Windows (`IContextMenu`) ผ่าน **เมนู Windows เพิ่มเติม** หรือกด **`Shift+คลิกขวา`** โดยตรง
- **เมนูคลิกขวาพื้นที่ว่าง**: คลิกขวาบนพื้นที่ว่างในแผงเพื่อสร้างโฟลเดอร์ใหม่, สร้างไฟล์ใหม่, วางไฟล์จากคลิปบอร์ด, รีเฟรช หรือเปิดโฟลเดอร์ Desktop

### การ์ดพรีวิวรูปภาพ (Picture Thumbnail Cards)
- ไฟล์ภาพ (เช่น PNG, JPEG, WebP, BMP) แสดงเป็นการ์ดภาพขนาดย่อแบบครอปสวยคมชัดบนกริดทันที ช่วยให้ค้นหาและเลือกดูรูปภาพได้ง่ายขึ้น

### ธีม ฟอนต์ และวอลเปเปอร์
- **3 ธีมหลัก**: **กราไฟต์ (Graphite)** โทนเข้มเริ่มต้น, **กลาส (Glass)** โปร่งแสงปรับสีตามวอลเปเปอร์ และ **ไอวอรี (Ivory)** โทนสว่างสบายตา
- **วอลเปเปอร์ในตัวและนำเข้าเอง**: เลือกภาพพื้นหลังที่มาพร้อมแอปหรือนำเข้าไฟล์ JPEG, PNG และ WebP จากเครื่อง (และลบภาพที่นำเข้าได้) ใช้กับแผงได้ทันที และกดตั้งเป็นพื้นหลัง Windows แยกต่างหากได้
- **ปรับแต่งได้ละเอียด**: สลับภาษา **ไทย / อังกฤษ**, เลือกฟอนต์ (รวมฟอนต์ **Anuphan** ที่มากับแอป), ปรับขนาดตัวอักษร, รูปแบบไอคอน, แถบหมวดแบบยุบได้, ขนาดแผง (**กะทัดรัด / มาตรฐาน / กว้าง**), เปิด/ปิดแอนิเมชัน, ซ่อนอัตโนมัติเมื่อคลิกนอกแผง และตั้งคีย์ลัดใหม่ได้เอง

### หมวดหมู่อัจฉริยะและการค้นหาแบบจัดอันดับ
- สร้าง **หมวดจัดเอง** หรือกำหนด **กฎตามนามสกุลไฟล์หลายนามสกุล** โดยเก็บเฉพาะรายการสมาชิก ไม่กระทบตำแหน่งไฟล์จริงบนดิสก์
- เลือกหลายรายการเพื่อเพิ่ม ย้าย หรือนำออกจากหมวด และใช้ปุ่ม **เพิ่มรายการ** ภายในหมวดจัดเองเพื่อเลือกจาก Desktop ได้สะดวก
- ค้นหาชื่อไฟล์หรือนามสกุลไฟล์พร้อมจัดอันดับความตรงกันแบบทันที ปรับการเรียงลำดับ และสลับหมวดไวด้วย `Ctrl+1`–`9`

### ประสิทธิภาพ ความปลอดภัย และการอัปเดต
- **โหมด Ghost Mode ประหยัดทรัพยากรสูงสุด**: สถาปัตยกรรมไฟล์เดียวสองโหมด รันโปรเซส Win32 ล้วนใน `--background` (RAM ขณะพัก ~0.4–2 MB, GPU 0 MB, CPU ~0%, ไม่พึ่งพา OpenGL) และเปิดโปรเซส UI แบบ Software Renderer (`--panel`) เฉพาะตอนเรียกใช้ พร้อมพักโปรเซสอัตโนมัติหลังซ่อนครบ 90 วินาที (ดูผลวัดใน [`docs/performance.md`](docs/performance.md))
- คอมไพล์เป็นไฟล์ไบนารีเนทีฟด้วย Rust + Slint พร้อม static CRT (`+crt-static`) และ LTO ปรับแต่งขนาดไฟล์
- ติดตั้งเฉพาะบัญชีผู้ใช้ปัจจุบัน ไม่ต้องใช้สิทธิ์ Administrator, ไม่มีระบบส่งข้อมูลกลับ (no telemetry), บันทึกค่าตั้งค่าแบบ atomic พร้อมจำกัดขนาดไฟล์และตรวจสอบค่า SHA-256 ของตัวติดตั้ง
- **ตรวจหาอัปเดตจาก GitHub วันละ 1 ครั้ง + อัปเดต MSI คลิกเดียวพร้อมยืนยัน SHA-256**: ตรวจหาเวอร์ชันใหม่จาก GitHub Releases ไม่เกินวันละ 1 ครั้งเฉพาะเมื่อเปิดแผง (ไม่มีการใช้เครือข่ายขณะซ่อนใน tray และเปิด/ปิดหรือกดตรวจเองได้ใน **ตั้งค่า → ทั่วไป → การอัปเดต**) ดาวน์โหลดผ่าน WinHTTP TLS 1.2+ โดยตรวจโฮสต์ที่เชื่อถือได้ทุก redirect hop, ตรวจสอบ SHA-256 ด้วย Windows CNG ก่อนเริ่มติดตั้ง MSI และคืนค่าไอคอนหน้าจอ Windows อย่างปลอดภัยก่อนปิดแอป

---

## ดาวน์โหลดและติดตั้ง

### วิธีที่ 1: ตัวติดตั้งแบบมีหน้าต่างโต้ตอบ (แนะนำ)

ดาวน์โหลด **`RustSpace-x64.msi`** (และ `RustSpace-x64.msi.sha256` สำหรับตรวจความถูกต้อง) จากหน้า [GitHub Releases](https://github.com/Aekkalak667/rust-space/releases/latest) แล้วดับเบิลคลิกเพื่อเปิดหน้าต่างติดตั้งภาษาอังกฤษ (**Rust Space Setup**)

หน้าต่างติดตั้งจะติ๊กตัวเลือกเริ่มต้นไว้ 3 รายการ (สามารถเอาเครื่องหมายออกได้ก่อนกดติดตั้ง):
- **Start Rust Space with Windows (Recommended)** — เปิดทำงานเงียบๆ ใน System Tray (`--background`) เมื่อเข้าสู่ระบบ Windows
- **Hide Windows desktop icons while Rust Space is running (Recommended)** — ซ่อนไอคอนหน้าจอ Windows ขณะ Rust Space ทำงาน และคืนค่าอัตโนมัติเมื่อปิดแอปหรือถอนการติดตั้ง
- **Create a Desktop shortcut** — สร้างไอคอนทางลัด **Rust Space** บนหน้าจอ Desktop

โปรแกรมติดตั้งเฉพาะบัญชี Windows ปัจจุบันที่ `%LOCALAPPDATA%\Programs\RustSpace` และสร้างทางลัดใน Start Menu รวมถึงบน Desktop (ตามค่าเริ่มต้น) ส่วนค่าตั้งค่าและภาพวอลเปเปอร์ที่นำเข้าจะเก็บไว้ที่ `%LOCALAPPDATA%\RustSpace`

### วิธีที่ 2: ติดตั้งแบบเงียบผ่านบรรทัดคำสั่ง (Silent CLI)

```powershell
# ติดตั้งแบบเงียบพร้อมตัวเลือกเริ่มต้นทั้งหมด
msiexec.exe /i "RustSpace-x64.msi" /qn /norestart

# ติดตั้งแบบเงียบโดยปิดตัวเลือกเริ่มต้น
msiexec.exe /i "RustSpace-x64.msi" START_WITH_WINDOWS=0 HIDE_DESKTOP_ICONS=0 CREATE_DESKTOP_SHORTCUT=0 /qn /norestart
```

พารามิเตอร์ MSI ที่รองรับ:
- `START_WITH_WINDOWS=0` — ไม่เปิดโปรแกรมอัตโนมัติพร้อม Windows
- `HIDE_DESKTOP_ICONS=0` — ไม่ซ่อนไอคอนหน้าจอ Windows โดยอัตโนมัติ
- `CREATE_DESKTOP_SHORTCUT=0` — ไม่สร้างไอคอนทางลัดบนหน้าจอ Desktop
- `LAUNCH_ON_EXIT=0` — ไม่เปิด Rust Space ทันทีหลังติดตั้งแบบโต้ตอบเสร็จ

### ตรวจสอบค่า SHA-256 (PowerShell)

```powershell
(Get-FileHash -Algorithm SHA256 .\RustSpace-x64.msi).Hash.ToLowerInvariant()
Get-Content .\RustSpace-x64.msi.sha256
```

### โหมดพื้นหลัง (System Tray)

เปิดแอปให้รออยู่ใน System Tray โดยยังไม่เปิดแผงหลัก:

```powershell
"%LOCALAPPDATA%\Programs\RustSpace\rust-space.exe" --background
```

### การถอนการติดตั้ง

ถอนการติดตั้งได้จาก **Windows Settings → Apps → Installed apps → Rust Space**, รันไฟล์ `.msi` ซ้ำแล้วเลือก **Uninstall** หรือใช้คำสั่งแบบเงียบ:

```powershell
msiexec.exe /x "RustSpace-x64.msi" /qn /norestart
```

การถอนการติดตั้งจะลบรายการเริ่มพร้อม Windows และคืนสถานะไอคอนหน้าจอ Windows ให้อัตโนมัติ

---

## คีย์ลัดการใช้งาน

| คีย์ลัด | การทำงาน |
| --- | --- |
| `Ctrl+Alt+Space` | เปิด/ซ่อนแผง Rust Space (ใช้งานได้ทุกหน้าต่าง ปรับเปลี่ยนได้ในตั้งค่า) |
| `ปุ่มลูกศร` | เลื่อนเลือกรายการบนกริด |
| `Enter` | เปิดรายการที่เลือก (หรือเปิดผลค้นหาลำดับแรก) |
| `Ctrl+Shift+Enter` | รันรายการที่เลือกในฐานะผู้ดูแลระบบ (Run as Administrator) |
| `Ctrl+F` | โฟกัสช่องค้นหา |
| `Ctrl+1` – `Ctrl+9` | สลับไปยังหมวดหมู่ลำดับที่ 1–9 |
| `Ctrl+,` | เปิดหน้าตั้งค่า |
| `Ctrl+Shift+N` | สร้างโฟลเดอร์ใหม่บน Desktop |
| `F2` | เปลี่ยนชื่อรายการที่เลือก |
| `Delete` | ลบรายการที่เลือกลงถังขยะ (Recycle Bin) |
| `Shift+Delete` | ลบรายการที่เลือกถาวร (มีหน้าต่างยืนยันก่อนลบ) |
| `Ctrl+C` / `Ctrl+X` / `Ctrl+V` | คัดลอก / ตัด / วาง เชื่อมคลิปบอร์ดกับ Windows Explorer |
| `Shift+F10` | เปิดเมนูคลิกขวาของรายการที่เลือก |
| `Shift+คลิกขวา` | เปิดเมนูคลิกขวาเนทีฟของ Windows (`IContextMenu`) โดยตรง |
| `F5` | รีเฟรชรายการ Desktop |
| `Esc` | ปิดเมนู/กล่องโต้ตอบ ออกจากโหมดเลือกหลายรายการ ล้างคำค้น หรือซ่อนแผง |

---

## การ Build จากซอร์สและทดสอบ

### สิ่งที่ต้องมี
- **Windows 10 / 11 (x64)**
- **Rust 1.95 ขึ้นไป** (`x86_64-pc-windows-msvc`)
- **Visual Studio Build Tools** พร้อมชุด **Desktop development with C++**
- **.NET 6 Runtime** *(ใช้เฉพาะตอนสร้างไฟล์ติดตั้ง `.msi`)*

### Build และรัน

```powershell
git clone https://github.com/Aekkalak667/rust-space.git
cd rust-space

cargo build --release --locked
.\target\release\rust-space.exe
```

### ตรวจสอบโค้ดและรันชุดทดสอบ

```powershell
cargo fmt --all -- --check
cargo clippy --tests --locked -- -D warnings
cargo test --release --locked

# ชุดทดสอบที่เชื่อมกับ Windows Desktop Shell และวอลเปเปอร์จริงในเซสชันปัจจุบัน
cargo test --release --locked -- --ignored
```

### สร้างไฟล์ติดตั้ง MSI

```powershell
.\installer\build.ps1
```

ไฟล์ `RustSpace-x64.msi` และ `RustSpace-x64.msi.sha256` จะถูกสร้างไว้ในโฟลเดอร์ `target\installer`

---

## ภาพรวมสถาปัตยกรรม

| ส่วนงาน | ไฟล์หลัก | หน้าที่ |
| --- | --- | --- |
| **แกนหลักของแอป** | `src/main.rs`, `src/panel_model.rs` | จุดเริ่มต้น Slint UI, จัดการเหตุการณ์ tray/hotkey, callback และการแปลงข้อมูลเข้าสู่ UI |
| **Desktop & Shell** | `src/desktop.rs`, `src/native.rs` | อ่านรายการ Desktop, พรีวิวรูปภาพ, จัดการไฟล์, คลิปบอร์ด Explorer, Drag & Drop, Live Sync, `IContextMenu` และการซ่อนไอคอนอย่างปลอดภัย |
| **หมวดหมู่และการค้นหา** | `src/catalog.rs`, `src/hotkey.rs` | จัดการหมวดจัดเองและกฎนามสกุลไฟล์, การค้นหาจัดอันดับ, การเรียงลำดับ และการตรวจคีย์ลัด |
| **รูปลักษณ์และค่าตั้งค่า** | `src/theme.rs`, `src/wallpaper.rs`, `src/icon_treatment.rs`, `src/preferences.rs`, `src/updater.rs` | ชุดสี Graphite/Glass/Ivory, ระบบวอลเปเปอร์, ลดพื้นขาวไอคอน, การบันทึก JSON แบบ atomic และระบบตรวจหา/อัปเดต MSI ยืนยัน SHA-256 ผ่าน WinHTTP + Windows CNG |
| **ส่วนติดต่อผู้ใช้** | `ui/panel.slint`, `ui/settings.slint`, `ui/categories.slint`, `ui/controls.slint`, `ui/artwork.slint` | UI ภาษาไทย/อังกฤษด้วย Slint พร้อมฟอนต์ Anuphan และภาพพื้นหลังในตัว |
| **ตัวติดตั้ง** | `build.rs`, `installer/RustSpace.wxs`, `installer/build.ps1` | ฝังไอคอนลง `.exe`, นิยามตัวติดตั้ง WiX v6, สร้างค่า SHA-256 และรองรับการเซ็นโค้ด |

---

## เอกสารและชุมชนผู้พัฒนา

- **แนวทางการร่วมพัฒนา**: อ่านได้ที่ [CONTRIBUTING.md](CONTRIBUTING.md)
- **นโยบายความปลอดภัย**: อ่านได้ที่ [SECURITY.md](SECURITY.md)
- **บันทึกการเปลี่ยนแปลง**: อ่านได้ที่ [CHANGELOG.md](CHANGELOG.md)
- **เอกสารออกแบบและผลวัดประสิทธิภาพ**: [แบบออกแบบและเกณฑ์ประสิทธิภาพ](docs/superpowers/specs/2026-12-10-rust-space-windows-design.md) · [ผลวัดประสิทธิภาพ](docs/performance.md)

---

## สัญญาอนุญาต (License)

- **Rust Space** เผยแพร่ภายใต้สัญญาอนุญาต [MIT License](LICENSE)
- **Slint** ใช้ภายใต้ [Slint Royalty-free License 2.0](https://slint.dev/docs/slint/src/overview/licensing.html) (แนบไฟล์สัญญาอนุญาตไปกับตัวติดตั้ง)
- ฟอนต์ **Anuphan** เผยแพร่ภายใต้ [SIL Open Font License 1.1](ui/fonts/OFL-Anuphan.txt)
