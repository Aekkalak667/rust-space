# Rust Space for Windows

Rust Space เปิดไฟล์ โฟลเดอร์ ช็อตคัต และไอคอนระบบจาก Desktop ด้วย Windows Shell หน้าต่างใช้ Rust และ Slint

## เริ่มใช้งาน

ดับเบิลคลิก `RustSpace-x64.msi` เพื่อเปิดหน้าต่างติดตั้งภาษาอังกฤษ (Setup Wizard) พร้อมตัวเลือกแนะนำที่ติ๊กไว้ให้ตั้งแต่เริ่มต้น ได้แก่ **Start Rust Space with Windows (Recommended)** และ **Hide Windows desktop icons while Rust Space is running (Recommended)** หรือติดตั้งแบบเงียบจาก PowerShell/CMD:

~~~text
msiexec.exe /i "RustSpace-x64.msi" /qn /norestart
~~~

สามารถปิดตัวเลือกเริ่มต้นระหว่างติดตั้งแบบเงียบได้ด้วยพารามิเตอร์ `START_WITH_WINDOWS=0` และ/หรือ `HIDE_DESKTOP_ICONS=0` (เช่น `msiexec.exe /i "RustSpace-x64.msi" START_WITH_WINDOWS=0 HIDE_DESKTOP_ICONS=0 /qn /norestart`)

แพ็กเกจติดตั้งให้บัญชี Windows ปัจจุบันไว้ที่ `%LOCALAPPDATA%\Programs\RustSpace` และเพิ่มทางลัด Rust Space ใน Start Menu หากต้องการถอนติดตั้ง ใช้คำสั่ง `msiexec.exe /x "RustSpace-x64.msi" /qn /norestart`

หาก build จากซอร์ส ให้ใช้ Rust 1.95 ขึ้นไป และ Visual Studio Build Tools ที่มี Desktop development with C++ สำหรับ MSVC

~~~powershell
cargo build --release --locked
.\target\release\rust-space.exe
~~~

ใช้ Ctrl+Alt+Space หรือไอคอนในพื้นที่แจ้งเตือนเพื่อเปิดและซ่อนแผง กดลูกศรและ Enter เพื่อเปิดรายการ หรือกด Esc เพื่อย้อนออกจากกล่อง เลิกเลือกหลายรายการ หรือซ่อนแผง

- หน้าหลักใช้ธีมกราไฟต์ พร้อมแถบหมวดแบบยุบได้ แถบเลื่อนสีตามธีม ปุ่มเรียงลำดับ การ์ดรูปภาพพรีวิวสำหรับไฟล์ภาพ และค้นหาชื่อไฟล์หรือนามสกุลที่อ่านจาก Desktop จริง พร้อม Live Sync อัปเดตรายการอัตโนมัติทันทีเมื่อไฟล์บน Desktop เปลี่ยนแปลง
- ใช้งานแทนหน้าจอ Desktop หลักได้เต็มรูปแบบ: คลิกเดียวเพื่อเลือก (รองรับ Ctrl+คลิก) และดับเบิลคลิกเพื่อเปิด (สลับเป็นคลิกเดียวเปิดได้ในตั้งค่า), กด `F2` เปลี่ยนชื่อ, `Del`/`Shift+Del` ลบลงถังขยะหรือลบถาวร และ `Ctrl+C` / `Ctrl+X` / `Ctrl+V` เชื่อมคลิปบอร์ดกับ Windows Explorer โดยตรง
- รองรับ Drag & Drop ทั้งสองทาง: ลากรายการจากแผงออกไปวางใน Windows Explorer หรือแอปอื่น และลากไฟล์จากภายนอกเข้ามาวางบนแผงเพื่อคัดลอกลง Desktop (หากกำลังเปิดหมวดที่จัดเอง ระบบจะเพิ่มเข้าหมวดนั้นให้อัตโนมัติ)
- สร้างหมวดจัดเองหรือเลือกตามนามสกุลไฟล์ได้ เลือกหลายรายการเพื่อเพิ่ม ย้าย หรือนำออกจากหมวด และใช้ **เพิ่มรายการ** จากหมวดที่จัดเองเพื่อเลือกจาก Desktop การจัดหมวดเก็บเฉพาะสมาชิกของหมวด
- ปุ่มเฟืองเปิดหน้าตั้งค่าภาษาไทยและอังกฤษ ธีม ฟอนต์ ขนาดตัวอักษร รูปแบบไอคอน ขนาดแผง โมชั่น ซ่อนอัตโนมัติเมื่อคลิกนอกแผง ซ่อนไอคอนหน้าจอ Windows อัตโนมัติอย่างปลอดภัย (คืนค่าอัตโนมัติเมื่อปิดแอปหรือถอนติดตั้ง) และเปิดเริ่มพร้อม Windows พร้อมเลือกคีย์ลัดที่แนะนำหรือพิมพ์คีย์ใหม่ที่หน้าการใช้งาน
- เลือกภาพที่มากับแอปหรือนำเข้าภาพ JPEG, PNG และ WebP จากเครื่อง ลบภาพที่นำเข้าได้ วอลเปเปอร์ที่เลือกใช้กับแผงเมื่อบันทึก และกดตั้งเป็นพื้นหลัง Windows แยกได้ ค่าที่บันทึกและรูปที่นำเข้าอยู่ใน `%LOCALAPPDATA%\RustSpace`
- คลิกขวาที่รายการเพื่อเปิดเมนูจัดการไฟล์เต็มรูปแบบ (เปิด เปลี่ยนชื่อ คัดลอก ตัด ลบ เปิดโฟลเดอร์ คัดลอกเส้นทาง ย้ายหรือนำออกจากหมวด เทียบไอคอนลดพื้นขาว เปิดคุณสมบัติ Windows และ **เมนู Windows เพิ่มเติม** ผ่าน `IContextMenu` หรือกด `Shift+คลิกขวา` โดยตรง) และคลิกขวาพื้นที่ว่างเพื่อสร้างโฟลเดอร์ใหม่ สร้างไฟล์ใหม่ วางไฟล์ รีเฟรช หรือเปิดโฟลเดอร์ Desktop
- ใช้ rust-space.exe --background เพื่อเริ่มที่ tray แล้วเปิดเมื่อจำเป็น (เมนู tray สลับซ่อน/แสดงไอคอนหน้าจอ Windows ได้ทันที)

## ตรวจจากซอร์ส

~~~powershell
cargo test --release --locked
cargo test --release --locked -- --ignored
~~~

ชุด ignored ใช้ทดสอบการอ่านรายการ Explorer และข้อมูลวอลเปเปอร์จาก Windows session ที่กำลังใช้งาน

## สร้าง MSI

ใช้ PowerShell บนเครื่อง build ที่มี .NET 6 Runtime และ Rust target `x86_64-pc-windows-msvc`

~~~powershell
.\installer\build.ps1
~~~

ไฟล์ MSI และค่า SHA-256 อยู่ใน `target\installer`

## แผนรุ่นติดตั้ง

[แบบออกแบบและเกณฑ์ประสิทธิภาพ](docs/superpowers/specs/2026-12-10-rust-space-windows-design.md) · [ความคืบหน้ารุ่น Windows และคำสั่งติดตั้งเป้าหมาย](docs/superpowers/plans/2026-12-10-rust-space-windows.md)

ฟอนต์ Anuphan แจกภายใต้ [SIL Open Font License](ui/fonts/OFL-Anuphan.txt)
