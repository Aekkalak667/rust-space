# ประสิทธิภาพของ Rust Space 0.1.0

ทดสอบรุ่น Windows x64 ที่ build แบบ release บน Windows build 26300 ที่มี 12 logical processors เปิดด้วย `rust-space.exe --background` แล้วรอให้หน้าต่างควบคุมของแอปพร้อมและแผงหลักยังซ่อนอยู่ หลังพัก 2 วินาที จับเวลา CPU ของโปรเซสเทียบกับเวลาจริงและจำนวน logical processors ประมาณ 2 นาที อ่าน private working set ของ PID เดียวกันท้ายการทดสอบ และยืนยันว่าแอปปิดตามปกติ

| รายการ | ผลวัด |
| --- | ---: |
| CPU เฉลี่ยทั้งเครื่องที่โปรเซสใช้ขณะซ่อน | 0.00% |
| Private working set ขณะซ่อน | 41.36 MiB |
| Working set รวมขณะซ่อน | 70.05 MiB |
| ไฟล์ `rust-space.exe` | 20.87 MiB |
| ไฟล์ `RustSpace-x64.msi` | 7.86 MiB |

ค่า CPU เป็นค่าที่รายงานตามความละเอียดของการวัดรอบเดียว

Windows Installer แตกแพ็กเกจจาก PowerShell และ CMD ได้ และ SHA-256 ของ executable ที่แตกออกมาตรงกับ release build

การทดสอบตามเกณฑ์ก่อนเผยแพร่ยังต้องวัดเฟรมแรก การค้นหาด้วยชุด Desktop 200 และ 1,000 รายการ การเปรียบเทียบ renderer และการเปิด–ซ่อน 100 รอบ [เกณฑ์ประสิทธิภาพ](superpowers/specs/2026-12-10-rust-space-windows-design.md#เป้าหมายเริ่มต้นก่อนวัดฐาน)
