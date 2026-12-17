// SPDX-License-Identifier: GPL-3.0-or-later
// Windows console setup. No PowerShell scripts, execution-policy changes,
// admin privileges or precompiled engine downloads are needed to build.
using System;
using System.IO;
using System.IO.Compression;
using System.Collections.Generic;
using System.Diagnostics;
using System.Text;
using System.Text.RegularExpressions;
using System.Net;
using System.Security.Cryptography;
using System.Web.Script.Serialization;

internal static class BuildEngine {
    const string Revision = "5c6340cd221b5b738eb7d7e24cb888c097bac423";
    static readonly string App = AppDomain.CurrentDomain.BaseDirectory;
    static readonly string Cache = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Delusion", "build", "rc1");
    static readonly string[] Shared = { "controller_bindings.rs", "languages.rs", "localization.rs", "locales.tsv", "mods.rs", "save_format.rs" };
    static readonly string[] LauncherFiles = { "defaults.ps1","install-directstorage.ps1","install-set.ps1","launch.ps1","libraries.ps1" };

    static string Hash(string file) {
        using (var sha = SHA256.Create())
        using (var input = File.OpenRead(file))
            return BitConverter.ToString(sha.ComputeHash(input)).Replace("-","").ToLowerInvariant();
    }
    static void Require(bool condition, string problem) {
        if (!condition) throw new InvalidDataException(problem);
    }
    static Dictionary<string,string> Manifest(string name) {
        var json = File.ReadAllText(Path.Combine(App,"engine",name+".json"));
        return new JavaScriptSerializer().Deserialize<Dictionary<string,string>>(json);
    }
    static string SafeFile(string root, string relative) {
        Require(Regex.IsMatch(relative, @"^[a-zA-Z0-9_./-]+$") && !relative.Contains("..") && !relative.StartsWith("/"), "Invalid manifest path.");
        string file = Path.GetFullPath(Path.Combine(root,relative));
        Require(file.StartsWith(Path.GetFullPath(root).TrimEnd('\\')+"\\",StringComparison.OrdinalIgnoreCase),"Unexpected file location.");
        return file;
    }
    static void Verify(string file, string hash) {
        Require(File.Exists(file) && Hash(file)==hash,"Unexpected or missing file: "+file);
    }
    static void Copy(string from, string to) {
        Directory.CreateDirectory(Path.GetDirectoryName(to));
        if (File.Exists(to)) {
            Require(Hash(to)==Hash(from),"Different version already present. Use a fresh folder: "+to);
            return;
        }
        File.Copy(from,to,false);
    }
    static void Extract(string zip, string src) {
        using (var z=ZipFile.OpenRead(zip)) {
            string prefix=null;
            foreach(var item in z.Entries) {
                if (!Regex.IsMatch(item.FullName,@"^[^/]+/Cargo\.toml$")) continue;
                Require(prefix==null,"Multiple source trees in archive.");
                prefix=item.FullName.Split('/')[0]+"/";
            }
            Require(prefix!=null,"Expected an LMB 0.6.3 source ZIP.");
            foreach(var pair in Manifest("inputs")) {
                var item=z.GetEntry(prefix+pair.Key);
                Require(item!=null && item.Length<=4194304,"Missing or invalid input: "+pair.Key);
                string file=SafeFile(src,pair.Key);
                Directory.CreateDirectory(Path.GetDirectoryName(file));
                item.ExtractToFile(file,false);
                Verify(file,pair.Value);
            }
        }
    }
    static string PathTool(string file) {
        foreach (string item in (Environment.GetEnvironmentVariable("PATH")??"").Split(';')) {
            string dir=Environment.ExpandEnvironmentVariables(item.Trim().Trim('"'));
            if(!Path.IsPathRooted(dir)) continue;
            string candidate=Path.Combine(dir,file);
            if(File.Exists(candidate)) return candidate;
        }
        return null;
    }
    static string RequiredTool(string file, string hint) {
        string tool=PathTool(file);
        Require(tool!=null,"Missing "+file+". "+hint+" Then reopen Setup.cmd.");
        return tool;
    }
    static string Compiler() {
        string folder=Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ProgramFilesX86),"Windows Kits","10","bin");
        if(Directory.Exists(folder)) {
            string[] versions=Directory.GetDirectories(folder,"10.*");
            Array.Sort(versions,StringComparer.OrdinalIgnoreCase);
            for(int i=versions.Length-1;i>=0;i--) {
                string f=Path.Combine(versions[i],"x64","dxc.exe");
                if(File.Exists(f)) return f;
            }
        }
        return RequiredTool("dxc.exe","Install the Windows SDK including the x64 DirectX Shader Compiler.");
    }
    static void Run(string wd,string program,string[] arguments,string target=null) {
        var args=new List<string>();
        foreach(string arg in arguments) {
            Require(!arg.Contains("\"") && !arg.EndsWith("\\"),"Invalid command argument.");
            args.Add("\""+arg+"\"");
        }
        var info=new ProcessStartInfo(program,String.Join(" ",args.ToArray())) {
            WorkingDirectory=wd, UseShellExecute=false
        };
        if(target!=null) {
            info.EnvironmentVariables.Remove("CARGO_ENCODED_RUSTFLAGS");
            info.EnvironmentVariables["CARGO_TARGET_DIR"]=target;
            info.EnvironmentVariables["RUSTFLAGS"]="-C target-cpu=x86-64-v3 -C link-arg=/OPT:REF -C link-arg=/OPT:NOICF -C link-arg=/PDBALTPATH:%_PDB%";
        }
        using (var p=Process.Start(info)) {
            p.WaitForExit();
            Require(p.ExitCode==0, Path.GetFileName(program)+" failed. See the messages above and README.md.");
        }
    }
    static void Menu(string source, string dxc) {
        string ui=Path.Combine(source,"crates","larp-ui-d3d12");
        string dir=Path.Combine(ui,"dxil");
        Directory.CreateDirectory(dir);
        var names=new List<string>();
        foreach(string spec in new[]{"ui_vs vs_6_0 vs_quad ui.hlsl","ui_ps ps_6_0 ps_ui ui.hlsl","glass_down cs_6_0 cs_down glass.hlsl","glass_up cs_6_0 cs_up glass.hlsl","resolve cs_6_0 cs_resolve resolve.hlsl"}) {
            var part=spec.Split(' ');
            string file=part[0]+".dxil";
            string root=part[0]+".rootsig";
            var args=new List<string>{"-nologo","-HV","2021","-O3","-Qstrip_debug","-Qstrip_reflect","-WX","-T",part[1],"-E",part[2],"-I","hlsl"};
            if(part[0]=="resolve")args.AddRange(new[]{"-D","RESOLVE_ENTRY"});
            args.AddRange(new[]{"-Fo","dxil/"+file,"hlsl/"+part[3]});
            Run(ui,dxc,args.ToArray());
            names.Add(file);
            if(part[0]=="ui_ps") continue;
            Run(ui,dxc,new[]{"-nologo","-dumpbin","-extractrootsignature","-Fo","dxil/"+root,"dxil/"+file});
            names.Add(root);
        }
        names.Sort(StringComparer.Ordinal);
        var lines=new StringBuilder();
        foreach(var n in names)lines.Append(Hash(Path.Combine(dir,n))).Append("  ").Append(n).Append('\n');
        File.WriteAllText(Path.Combine(dir,"SHA256SUMS"),lines.ToString(),Encoding.ASCII);
    }
    static void Build(string[] args) {
        bool check=false,offline=false;
        string work=Cache, zip=null, target=null;
        for(int i=0;i<args.Length;i++) {
            switch(args[i]) {
                case "--check": check=true; break;
                case "--offline": offline=true; break;
                case "--source": zip=Path.GetFullPath(args[++i]); break;
                case "--work": work=Path.GetFullPath(args[++i]); break;
                case "--target": target=Path.GetFullPath(args[++i]); break;
                default: throw new ArgumentException("Unknown option "+args[i]);
            }
        }
        string bin=Path.Combine(App,"bin");
        string engine=Path.Combine(bin,"larp.exe");
        if(!check && File.Exists(engine)) {
            Console.WriteLine("An engine already exists. Use a new folder to rebuild. To play, open Delusion.exe.");
            return;
        }
        var git=RequiredTool("git.exe","Install Git for Windows.");
        var cargo=check?null:RequiredTool("cargo.exe","Install Rustup with MSVC.");
        var dxc=check?null:Compiler();
        Require(check||File.Exists(Path.Combine(App,"Delusion.exe")),"Build the launcher or use the Windows release ZIP.");
        Directory.CreateDirectory(work);
        target=target??Path.Combine(work,"target");
        zip=zip??Path.Combine(work,"lmb-source.zip");
        if(!File.Exists(zip)) {
            Require(!offline,"Offline setup needs a local LMB 0.6.3 source ZIP.");
            Console.WriteLine("Downloading pinned open-source LMB 0.6.3 sources...");
            string part=Path.Combine(work,"download-"+Guid.NewGuid().ToString("N")+".part");
            ServicePointManager.SecurityProtocol=SecurityProtocolType.Tls12;
            using(var client=new WebClient()) {
                client.Headers["User-Agent"]="Delusion-RC1-Setup";
                client.DownloadFile("https://codeload.github.com/larp-more-better/larp-more-better/zip/"+Revision,part);
            }
            File.Move(part,zip);
        }
        var source=Path.Combine(work,"source-"+Guid.NewGuid().ToString("N").Substring(0,12));
        Directory.CreateDirectory(source);
        Console.WriteLine("Checking engine source files...");
        Extract(zip,source);
        foreach(var f in Shared) {
            string shared=Path.Combine("crates","larp-core","src",f);
            Copy(Path.Combine(App,shared), Path.Combine(source,shared));
        }
        string patch=Path.Combine(App,"engine","delusion.patch");
        Run(source,git,new[]{"-c","core.autocrlf=false","apply","--whitespace=nowarn","--check",patch});
        Run(source,git,new[]{"-c","core.autocrlf=false","apply","--whitespace=nowarn",patch});
        foreach(var pair in Manifest("expected")) Verify(SafeFile(source,pair.Key),pair.Value);
        Console.WriteLine("Source verification passed.");
        if(check)return;
        Console.WriteLine("Compiling menu shaders...");
        Menu(source,dxc);
        Console.WriteLine("Building your engine. This may take several minutes.");
        var build=new List<string>{"build","--locked","--release","-p","larp","--bin","larp","-j","4"};
        if(offline)build.Add("--offline");
        Run(source,cargo,build.ToArray(),target);
        foreach(var file in LauncherFiles) Copy(Path.Combine(App,"package","bin",file),Path.Combine(bin,file));
        Copy(Path.Combine(source,"packaging","shader_tune_table.json"), Path.Combine(bin,"shader_tune_table.json"));
        Copy(Path.Combine(source,"crates","larp-formats","src","bcpack-tables.bin"), Path.Combine(bin,"bcpack-tables.bin"));
        if(!File.Exists(Path.Combine(App,"bindings.ini"))) Copy(Path.Combine(App,"package","bindings.ini"),Path.Combine(App,"bindings.ini"));
        Copy(Path.Combine(target,"release","larp.exe"),engine);
        Console.WriteLine("Done. Open Delusion.exe and install the required libraries on the Setup screen.");
    }
    static int Main(string[] args) {
        try {Build(args);return 0;}
        catch(Exception e){Console.Error.WriteLine("Setup stopped: "+e.Message);return 1;}
    }
}
