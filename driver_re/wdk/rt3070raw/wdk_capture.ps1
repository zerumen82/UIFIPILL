param([int]$Secs = 30, [string]$Out = 'C:\Users\INdaHouse\AppData\Local\Temp\opencode\wdk\wdk_deauth.pcap', [string]$Log = 'C:\Users\INdaHouse\AppData\Local\Temp\opencode\wdk\wdk_capture.log')
if (-not ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
  $a=@('-NoProfile','-ExecutionPolicy','Bypass','-File',"`"$PSCommandPath`"",'-Secs',"$Secs",'-Out',"`"$Out`"",'-Log',"`"$Log`"")
  Start-Process powershell.exe -ArgumentList $a -Verb RunAs | Out-Null
  exit 0
}
$ErrorActionPreference = 'Continue'
$guid = '0975864a-d068-4efe-8cea-a544e035551e'   # RT73 (Wi-Fi 7)
$dev  = "\Device\NPF_WIFI_{$($guid.ToUpper())}"
$wh   = 'C:\Windows\System32\Npcap\WlanHelper.exe'
function L($m) { "$(Get-Date -Format 'HH:mm:ss') $m" | Out-File $Log -Append -Encoding utf8 }
Set-Content $Log "=== captura RT73 monitor ch1 $(Get-Date) ==="

$cs = @'
using System;
using System.Text;
using System.Collections.Generic;
using System.Runtime.InteropServices;
public class WdkCap {
 [DllImport(@"C:\Windows\System32\Npcap\wpcap.dll", CharSet=CharSet.Ansi)] public static extern IntPtr pcap_create(string d, StringBuilder e);
 [DllImport(@"C:\Windows\System32\Npcap\wpcap.dll")] public static extern int pcap_set_snaplen(IntPtr p,int v);
 [DllImport(@"C:\Windows\System32\Npcap\wpcap.dll")] public static extern int pcap_set_timeout(IntPtr p,int v);
 [DllImport(@"C:\Windows\System32\Npcap\wpcap.dll")] public static extern int pcap_activate(IntPtr p);
 [DllImport(@"C:\Windows\System32\Npcap\wpcap.dll")] public static extern int pcap_datalink(IntPtr p);
 [DllImport(@"C:\Windows\System32\Npcap\wpcap.dll")] public static extern int pcap_next_ex(IntPtr p, out IntPtr h, out IntPtr d);
 [DllImport(@"C:\Windows\System32\Npcap\wpcap.dll", CharSet=CharSet.Ansi)] public static extern IntPtr pcap_dump_open(IntPtr p, string f);
 [DllImport(@"C:\Windows\System32\Npcap\wpcap.dll")] public static extern void pcap_dump(IntPtr u, IntPtr h, IntPtr d);
 [DllImport(@"C:\Windows\System32\Npcap\wpcap.dll")] public static extern void pcap_dump_close(IntPtr u);
 [DllImport(@"C:\Windows\System32\Npcap\wpcap.dll")] public static extern void pcap_close(IntPtr p);
 public static string Run(string dev, string file, int secs) {
  var eb=new StringBuilder(512); IntPtr p=pcap_create(dev,eb);
  if(p==IntPtr.Zero) return "OPEN_FAIL "+eb.ToString().Trim();
  pcap_set_snaplen(p,65535); pcap_set_timeout(p,500);
  int ac=pcap_activate(p); if(ac!=0) return "ACTIVATE_FAIL "+ac;
  int dlt=pcap_datalink(p); IntPtr du=pcap_dump_open(p,file);
  long total=0; int beacon=0, deauth=0, eapol=0; var sa=new Dictionary<string,int>(); var ssids=new Dictionary<string,int>();
  var end=DateTime.UtcNow.AddSeconds(secs); IntPtr h,d;
  while(DateTime.UtcNow<end){ int rc=pcap_next_ex(p,out h,out d); if(rc==0)continue; if(rc<0)break;
   total++; if(du!=IntPtr.Zero) pcap_dump(du,h,d);
   int cl=Marshal.ReadInt32(h,8); if(cl<=0||cl>65535)continue; int b0=0;
   if(cl>4&&Marshal.ReadByte(d,0)==0){int rl=Marshal.ReadByte(d,2)|(Marshal.ReadByte(d,3)<<8); if(rl>=8&&rl<cl)b0=rl;}
   if(b0+24>cl)continue; int fc=Marshal.ReadByte(d,b0)|(Marshal.ReadByte(d,b0+1)<<8);
   int t=(fc>>2)&3, sub=(fc>>4)&15;
   if(t==0&&sub==8){ beacon++;
     string ssid=""; int ie=b0+24+12; int iend=b0+cl;
     while(ie+2<iend){ int id=Marshal.ReadByte(d,ie), ln=Marshal.ReadByte(d,ie+1);
       if(id==0&&ln>0&&ln<=32&&ie+2+ln<=iend){ var bb=new byte[ln];
         for(int k=0;k<ln;k++)bb[k]=Marshal.ReadByte(d,ie+2+k);
         ssid=Encoding.UTF8.GetString(bb); break; }
       if(ln==0)break; ie+=2+ln; }
     if(ssid.Length>0){ if(!ssids.ContainsKey(ssid))ssids[ssid]=0; ssids[ssid]++; }
   }
   if(t==0&&sub==12){deauth++; if(b0+16<=cl){string s=string.Format("{0:x2}:{1:x2}:{2:x2}:{3:x2}:{4:x2}:{5:x2}",Marshal.ReadByte(d,b0+10),Marshal.ReadByte(d,b0+11),Marshal.ReadByte(d,b0+12),Marshal.ReadByte(d,b0+13),Marshal.ReadByte(d,b0+14),Marshal.ReadByte(d,b0+15)); if(!sa.ContainsKey(s))sa[s]=0; sa[s]++;}}
   if(t==2){int qos=((fc&0x80)!=0)?2:0; int llc=b0+24+qos;
    if(llc+10<=cl&&Marshal.ReadByte(d,llc+6)==0x88&&Marshal.ReadByte(d,llc+7)==0x8e)eapol++;}
  }
  if(du!=IntPtr.Zero)pcap_dump_close(du); pcap_close(p);
  string r="dlt="+dlt+" TOTAL="+total+" beacons="+beacon+" DEAUTH="+deauth+" EAPOL="+eapol;
  foreach(var kv in sa)r+=" SA["+kv.Key+" x"+kv.Value+"]";
  foreach(var kv in ssids)r+=" SSID["+kv.Key+" x"+kv.Value+"]"; return r;
 }
}
'@
try { Add-Type -TypeDefinition $cs -ErrorAction Stop } catch { L "Add-Type FAIL: $($_.Exception.Message)"; exit 1 }
L "monitor: $((& $wh $guid mode monitor 2>&1 | Out-String).Trim())"
L "ch1: $((& $wh $guid channel 1 2>&1 | Out-String).Trim())"
Start-Sleep -Milliseconds 800
L "canal leido: $((& $wh $guid channel 2>&1 | Select-Object -First 1 | Out-String).Trim())"
L "RESULT: $([WdkCap]::Run($dev,$Out,$Secs))"
L "restore: $((& $wh $guid mode managed 2>&1 | Out-String).Trim())"
L 'FIN'
