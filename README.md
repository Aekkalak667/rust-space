# Rust Space

โปรแกรมเปิดไฟล์ โฟลเดอร์ ช็อตคัต และไอคอนระบบจาก Desktop บน Windows ใช้ Rust, Slint และ Windows Shell

repo นี้เริ่มจากฐาน Desktop Panel ที่ทำงานแบบ native ส่วนหน้าตาและฟีเจอร์ที่ออกแบบไว้จะพอร์ตตามแผนรุ่น Windows ชื่อไฟล์ที่ build ได้ในฐานนี้คือ desktop-panel.exe

## สร้างและทดสอบจากซอร์ส

ต้องมี Rust 1.95 ขึ้นไปและ Visual Studio Build Tools ที่มี C++ Desktop Development สำหรับ MSVC

~~~powershell
cargo test --locked
cargo build --release --locked
.\target\release\desktop-panel.exe
~~~

ฐานปัจจุบันใช้ Ctrl+Alt+Space หรือไอคอนในพื้นที่แจ้งเตือนเพื่อเปิดและซ่อนแผง ช่องค้นหากรองตามชื่อ กด Enter จากรายการที่เลือกเพื่อเปิดผ่าน Windows Shell และกด Esc เพื่อซ่อน

## รุ่นติดตั้ง Windows

[แบบออกแบบและเกณฑ์ประสิทธิภาพ](docs/superpowers/specs/2026-12-10-rust-space-windows-design.md) · [แผนพัฒนาและคำสั่ง PowerShell / CMD](docs/superpowers/plans/2026-12-10-rust-space-windows.md)

MSI และ WinGet อยู่ในแผนเผยแพร่ รุ่นใน repo นี้เรียกได้จากไฟล์ที่ build ด้วย Cargo

ฟอนต์ Anuphan ใช้ [SIL Open Font License](ui/fonts/OFL-Anuphan.txt)
