# Eject a card reader's volume on Windows (run by Siftshot with __LETTER__ replaced by the drive letter).
# Removable readers get the shell's Eject verb. Readers that report as fixed disks (e.g. ProGrade
# CFexpress/SD) have no Eject verb, so this asks Plug and Play to eject the reader's USB device, like
# "Safely Remove Hardware". Prints "ejected" once the volume is gone, else "busy".
$L='__LETTER__'
try { (New-Object -ComObject Shell.Application).Namespace(17).ParseName("$L`:").InvokeVerb('Eject') } catch {}
Start-Sleep -Milliseconds 2500
if (-not (Test-Path "$L`:\")) { 'ejected'; exit }
Add-Type @"
using System; using System.Runtime.InteropServices; using System.Text;
public static class Cfg {
  [DllImport("cfgmgr32.dll", CharSet=CharSet.Unicode)] public static extern int CM_Locate_DevNodeW(out int d, string id, int f);
  [DllImport("cfgmgr32.dll")] public static extern int CM_Get_Parent(out int p, int d, int f);
  [DllImport("cfgmgr32.dll", CharSet=CharSet.Unicode)] public static extern int CM_Get_Device_IDW(int d, StringBuilder b, int l, int f);
  [DllImport("cfgmgr32.dll", CharSet=CharSet.Unicode)] public static extern int CM_Request_Device_EjectW(int d, out int v, StringBuilder n, int l, int f);
}
"@
$disk = (Get-Partition -DriveLetter $L).DiskNumber
$pnp = (Get-CimInstance Win32_DiskDrive | Where-Object { $_.Index -eq $disk }).PNPDeviceID
$cur = 0; [void][Cfg]::CM_Locate_DevNodeW([ref]$cur, $pnp, 0)
for ($i = 0; $i -lt 4; $i++) {
  $sb = New-Object System.Text.StringBuilder 512; [void][Cfg]::CM_Get_Device_IDW($cur, $sb, 512, 0)
  if ($sb.ToString() -like 'USB\*') { $v = 0; $n = New-Object System.Text.StringBuilder 512; [void][Cfg]::CM_Request_Device_EjectW($cur, [ref]$v, $n, 512, 0); break }
  $p = 0; if ([Cfg]::CM_Get_Parent([ref]$p, $cur, 0) -ne 0) { break }; $cur = $p
}
Start-Sleep -Milliseconds 2500
if (Test-Path "$L`:\") { 'busy' } else { 'ejected' }
