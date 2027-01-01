// Canonical valid-fixture Go reference only, not a production History parser.
package main

import (
    "bytes"
    "encoding/json"
    "fmt"
    "io"
    "math"
    "os"
    "path/filepath"
    "sort"
    "strconv"
    "strings"
)

const limit = 1024 * 1024

type measurement struct {
    Schema string
    Verified bool
    Profile string
    PhosVersion string `json:"phos_version"`
    Samples int
    SamplesNS []uint64 `json:"samples_ns"`
    ReferenceRuns int `json:"reference_runs"`
    WarmupMS int `json:"warmup_ms"`
    WarmupRuns int `json:"warmup_runs"`
    WarmupNS uint64 `json:"warmup_ns"`
    StdoutBytes uint64 `json:"stdout_bytes"`
    StderrBytes uint64 `json:"stderr_bytes"`
    Median float64 `json:"median_ns"`
    Minimum uint64 `json:"min_ns"`
    Maximum uint64 `json:"max_ns"`
    Stddev float64 `json:"stddev_ns"`
}
type report struct {
    Schema string
    PhosVersion string `json:"phos_version"`
    RustcVersion string `json:"rustc_version"`
    OS, Arch, Profile, Metric, Unit, Direction string
    RunID string `json:"run_id"`
    Cases []struct {
        Name string
        Value float64
        Measurement measurement
    }
}

func check(ok bool, why string) {
    if !ok { fmt.Fprintln(os.Stderr, why); os.Exit(1) }
}
func must(err error) {
    if err != nil { fmt.Fprintln(os.Stderr, err); os.Exit(1) }
}
func validID(s string) bool {
    if len(s)!=56 { return false }
    for i:=range s {
        b:=s[i]
        if !(b>='0'&&b<='9'||b>='a'&&b<='f') { return false }
    }
    return true
}
func readBounded(path string) []byte {
    m, err:=os.Lstat(path); must(err)
    check(m.Mode().IsRegular(),"nonregular history file")
    f, err:=os.Open(path); must(err)
    defer f.Close()
    m, err=f.Stat(); must(err)
    check(m.Mode().IsRegular(),"nonregular history file")
    b, err:=io.ReadAll(io.LimitReader(f,limit+1)); must(err)
    check(len(b)<=limit,"oversized report")
    return b
}
func line(dir,name string) string {
    id,ok:=strings.CutSuffix(name,".json")
    check(ok&&validID(id),"invalid history ID")
    var r report
    must(json.Unmarshal(readBounded(filepath.Join(dir,name)),&r))
    check(r.Schema=="phos-bench-report-v1"&&r.RunID==id&&len(r.Cases)==1,"report identity/schema/cases")
    check(r.PhosVersion=="test"&&r.RustcVersion=="test"&&r.OS=="test"&&r.Arch=="test"&&r.Profile=="dev"&&r.Metric=="median_wall_time"&&r.Unit=="ns"&&r.Direction=="lower","report metadata")
    c:=r.Cases[0]; m:=c.Measurement
    check(c.Name=="case"&&m.Schema=="phos-bench-v1"&&m.Verified&&m.Profile==r.Profile&&m.PhosVersion==r.PhosVersion,"measurement metadata")
    check(m.Samples>=1&&m.Samples<=1000&&m.Samples==len(m.SamplesNS)&&m.ReferenceRuns==1,"sample count/reference")
    check(m.WarmupMS==0&&m.WarmupRuns==0&&m.WarmupNS==0&&m.StdoutBytes==0&&m.StderrBytes==0,"fixture warmup/output values")
    sorted:=append([]uint64(nil),m.SamplesNS...)
    sort.Slice(sorted,func(i,j int)bool{return sorted[i]<sorted[j]})
    n:=len(sorted); median:=float64(sorted[n/2])
    if n%2==0 { median=float64(sorted[n/2-1])/2+float64(sorted[n/2])/2 }
    var mean,m2 float64
    for i,v:=range m.SamplesNS {
        check(v<=1<<53,"sample exceeds reference integer domain")
        x:=float64(v); delta:=x-mean;mean+=delta/float64(i+1);m2+=delta*(x-mean)
    }
    sd,err:=strconv.ParseFloat(strconv.FormatFloat(math.Sqrt(math.Max(0,m2/float64(n))),'f',3,64),64);must(err)
    check(median==m.Median&&median==c.Value&&sorted[0]==m.Minimum&&sorted[n-1]==m.Maximum&&sd==m.Stddev,"inconsistent measurement stats")
    return fmt.Sprintf("%s\tFall: %q\tProfil: %q\tMedian: %s %s",id,c.Name,r.Profile,strconv.FormatFloat(median,'f',-1,64),r.Unit)
}
func main() {
    check(len(os.Args)==3,"usage: go-history PROJECT_ROOT BENCH_DIR")
    root,err:=filepath.Abs(os.Args[1]);must(err);root,err=filepath.EvalSymlinks(root);must(err)
    bench:=os.Args[2]
    marker,err:=os.ReadFile(filepath.Join(filepath.Dir(bench),"project-root"));must(err)
    check(bytes.Equal(marker,[]byte(root)),"project marker mismatch")
    entries,err:=os.ReadDir(bench);must(err) // sorted by filename
    rows:=make([]string,0,len(entries))
    for _,entry:=range entries {
        if strings.HasPrefix(entry.Name(),".pending-") { continue }
        rows=append(rows,line(bench,entry.Name()))
    }
    for _,row:=range rows { fmt.Println(row) }
}
