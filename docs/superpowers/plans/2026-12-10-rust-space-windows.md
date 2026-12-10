# แผนพัฒนาและติดตั้ง Rust Space บน Windows

**เป้าหมาย** พอร์ตแบบจำลองเป็นแอป Windows จากซอร์สเดิม และส่งมอบ MSI x64 แบบต่อผู้ใช้ที่ติดตั้งผ่าน PowerShell และ CMD ได้

**สแต็ก** Rust 1.95 ขึ้นไป, Slint, Windows Shell, MSVC และ WiX สำหรับแพ็กเกจ

**แบบออกแบบ** [Rust Space รุ่น Windows จริง](../specs/2026-12-10-rust-space-windows-design.md)

## สถานะรุ่น 0.1.0

รุ่นแรกใช้ `target\release\rust-space.exe` และมี MSI x64 แบบต่อผู้ใช้ใน `target\installer` รุ่นนี้มีหน้าหลักกราไฟต์ แถบหมวดแบบยุบได้ การเพิ่มและย้ายหลายรายการ ภาษาไทยและอังกฤษ ฟอนต์ ธีม ขนาดแผง คีย์ลัดที่ตั้งได้ และโมชั่นตาม Windows ภาพวอลเปเปอร์ 6 ภาพมาจากชุดในแบบจำลองและเปิดดูรูปย่อก่อนโหลดภาพของแผงจริง เครื่องมือปรับไอคอนใช้ภาพก่อนและหลังและบันทึกเป็นรายรายการ

นำเข้าภาพ JPEG, PNG และ WebP ได้ รูปที่นำเข้าถูกเก็บในโฟลเดอร์ข้อมูลของ Rust Space และสร้างรูปย่อแยกต่างหาก การทดสอบติดตั้งและอัปเกรดบน Windows สะอาด รวมถึงการวัดประสิทธิภาพเต็มชุดยังใช้รายการตรวจรับด้านล่าง

ชุดทดสอบผ่าน 18 รายการ MSI ผ่านการตรวจด้วย WiX และทดสอบการแตกไฟล์จาก PowerShell และ CMD แล้ว การวัดตอนแอปซ่อนใน tray ใช้เวลาประมาณ 2 นาที [ผลทดสอบประสิทธิภาพ](../../performance.md)

## 0. ตั้งฐาน repo

- [x] สร้าง repo แยกและนำซอร์ส Rust, Cargo.lock, UI Slint และฟอนต์จาก Desktop Panel มาเป็นฐาน
- [x] สร้าง release build ด้วย cargo build --release --locked --offline --jobs 4
- [x] ทดสอบ release ผ่าน 11 รายการ แล้วรันชุดทดสอบที่ต้องใช้ Windows session ผ่านอีก 2 รายการ ได้แก่ การอ่านไอคอน Desktop และการอ่านภาพหรือสีพื้นหลัง Windows

ไฟล์ฐาน target\release\desktop-panel.exe มีขนาด 15.29 MiB ค่านี้เป็นขนาดไบนารีที่วัดได้ ส่วนเวลาเปิดแผง แรม CPU และขนาด MSI เป็นรายการวัดของงานถัดไป

## 1. วัดฐานและลดงานเบื้องหลัง

**ไฟล์หลัก** src/main.rs, src/desktop.rs, src/native.rs, src/wallpaper.rs, src/panel_model.rs และ Cargo.toml

- [ ] เก็บค่าเวลาเปิดแผง เฟรมแรก ค้นหา แรม และ CPU จาก release build ด้วยชุดข้อมูลอ้างอิงในแบบออกแบบ บันทึกผลที่ docs/performance.md
- [x] เปลี่ยน worker ตอนคิวว่างจากการปลุกทุก 200 ms เป็นการรอคำสั่งพร้อม message pump รักษาการเปิดรายการ และยกเลิกคิวโหลดไอคอนที่ยังไม่เริ่มเมื่อซ่อนแผง
- [ ] เก็บชื่อที่ normalize แล้วต่อรายการและค้นจาก snapshot เดิมระหว่างรีเฟรช ใช้ generation ทดสอบว่าคำตอบเก่าไม่ทับรายการล่าสุดหรือเปิดผิดไฟล์
- [ ] ให้ไอคอนในพื้นที่ที่กำลังเห็นมาก่อน คุมแคช LRU ที่ 12 MiB หรือ 256 รายการ ทดสอบการเปลี่ยนไฟล์และการเปลี่ยน DPI ของจอ
- [ ] วัด Software และ FemtoVG ที่ 100% และ 150% DPI รวมถึงเปิด–ซ่อน 100 รอบ ใช้ผลเปรียบเทียบเลือก renderer ของรุ่นส่งมอบ

**ตรวจรับ** รายงานก่อน–หลังบนชุดข้อมูลเดียวกัน ทดสอบกรณี Shell รีเฟรชระหว่างเปิดไฟล์ และตรวจงบทั้งหมดในแบบออกแบบ

## 2. พอร์ตหน้าตั้งค่าและการจัดหมวด

**ไฟล์หลัก** ui/panel.slint, ui/settings.slint, src/main.rs, src/native.rs, src/preferences.rs และ src/catalog.rs

- [x] ใส่ชื่อ Rust Space และไอคอน tray พอร์ตกริดกราไฟต์ แถบหมวด และหน้าตั้งค่าขนาดเดียวกันทุกหมวด
- [ ] เก็บค่าตั้งและหมวดใต้ %LOCALAPPDATA%\RustSpace แบบมี schema version และแทนที่ไฟล์อย่างปลอดภัย ทดสอบข้อมูลเสียหาย การปิดกะทันหัน และข้อมูลจากรุ่นก่อน
- [ ] จองคีย์ลัดใหม่สำเร็จก่อนสลับค่าที่ใช้งาน ทดสอบคีย์ชน คีย์เดิมยังใช้ได้ และเปิดผ่าน tray
- [ ] ทำหมวด manual และ rule โดยอ้างอิงรายการ Shell ที่ระบุซ้ำได้ รองรับเลือก เพิ่ม และย้ายหลายรายการ เก็บสมาชิกหลายหมวด ทดสอบ Desktop ที่ย้ายไป OneDrive และรายการที่เปลี่ยนชื่อหรือลบ
- [ ] พอร์ตโมชั่นของแผง กล่องโต้ตอบ ดรอปดาวน์ และการเลือกตามแบบที่ตกลง ทดสอบการกดสลับเร็วและ Animation effects

**ตรวจรับ** ใช้แป้นพิมพ์เปิดไฟล์และไอคอนระบบได้ หมวดที่สร้างอยู่ข้ามการเริ่มใหม่ และการจัดหมวดเปลี่ยนเฉพาะข้อมูลสมาชิกในแอป

## 3. เพิ่มวอลเปเปอร์และการปรับไอคอน

**ไฟล์หลัก** src/wallpaper.rs, src/desktop.rs, src/preferences.rs, ui/settings.slint และ ui/icon-inspector.slint

- [ ] แยก metadata และรูปย่อ 384 px ออกจากรูปเต็ม โหลดเฉพาะที่ใช้งาน จำกัดแคชภาพ 16 MiB และแยกการดูตัวอย่างจากการตั้งภาพ Windows จริง
- [ ] ทดสอบภาพใหญ่ รูปเสีย และเลือกภาพซ้ำก่อนผลเดิมกลับมา วัดว่าค้นหาและสลับหน้าตั้งค่าได้ระหว่างถอดรหัสรูป
- [ ] แสดงภาพไอคอนก่อน–หลัง เก็บต้นฉบับไว้เพื่อกู้คืน และทดสอบไอคอนความละเอียดต่ำกับโลโก้สีขาวจริง

**ตรวจรับ** ภาพล่าสุดชนะคำขอก่อนหน้า และการซ่อนแผงไม่เริ่มถอดรหัสภาพใหม่โดยไม่มีคำขอ

## 4. ทำตัวติดตั้ง Windows

**ไฟล์ที่จะเพิ่ม** packaging/windows/RustSpace.wxs, .config/dotnet-tools.json, docs/install-windows.md และขั้นตอน build บน Windows

- [x] ล็อก WiX ใน repo สร้าง MSI x64 จาก release binary พร้อมไอคอนและไฟล์สิทธิ์ฟอนต์
- [x] ใช้ Scope แบบ per-user ลง %LOCALAPPDATA%\Programs\RustSpace สร้างทางลัด Start Menu กำหนด UpgradeCode คงที่และเปลี่ยน ProductVersion ตามรุ่น
- [ ] ทดสอบติดตั้งผ่าน PowerShell และ CMD จากบัญชี standard user บน Windows สะอาดที่ไม่มี Rust หรือ Build Tools ตรวจ DLL ที่ต้องใช้และทดสอบเปิดจากทางลัด
- [ ] ทดสอบอัปเกรดขณะแอปรันและถอนติดตั้งแบบเงียบ ตรวจสถานะคืนค่า log และการเก็บข้อมูลผู้ใช้ข้ามการอัปเกรด
- [x] เก็บ MSI และ SHA-256 จาก build เดียวกัน
- [ ] เมื่อเผยแพร่จึงยืนยันชื่อแพ็กเกจและสร้าง manifest ของ WinGet จาก URL จริง

**ตรวจรับ** คำสั่งทั้งสองเชลล์ติดตั้ง อัปเกรด และถอนได้ ทางลัดใช้ไบนารีที่ติดตั้ง และ log ตรวจผลได้

### คำสั่งเป้าหมาย PowerShell

ใช้เมื่อมีไฟล์ RustSpace-x64.msi ที่สร้างและทดสอบแล้ว

~~~powershell
$msi = (Resolve-Path -LiteralPath '.\RustSpace-x64.msi').Path
$log = Join-Path $env:TEMP 'RustSpace-install.log'
$arguments = @('/i', ('"{0}"' -f $msi), '/qn', '/norestart', '/L*v', ('"{0}"' -f $log))
$result = Start-Process -FilePath "$env:WINDIR\System32\msiexec.exe" -ArgumentList $arguments -Wait -PassThru -WindowStyle Hidden
$result.ExitCode
~~~

### คำสั่งเป้าหมาย CMD

~~~cmd
start "" /b /wait msiexec.exe /i "%CD%\RustSpace-x64.msi" /qn /norestart /L*v "%TEMP%\RustSpace-install.log"
echo %ERRORLEVEL%
~~~

ถอนติดตั้งด้วย /x และ MSI รุ่นที่ติดตั้งหรือ ProductCode ของรุ่นนั้น รหัส 0 คือสำเร็จ และ 3010 คือสำเร็จโดยต้องรีสตาร์ต เมื่อเผยแพร่ใน WinGet แล้วใช้ package ID ที่ลงทะเบียนจริงพร้อม --exact และ --scope user [ตัวเลือก msiexec](https://learn.microsoft.com/en-us/windows/win32/msi/standard-installer-command-line-options) · [รหัส Windows Installer](https://learn.microsoft.com/en-us/windows/win32/msi/error-codes) · [WinGet install](https://learn.microsoft.com/en-us/windows/package-manager/winget/install)
