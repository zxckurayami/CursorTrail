import argparse,ctypes,json,math,subprocess,time
from pathlib import Path
import psutil
ROOT=Path(__file__).resolve().parents[1]
config=ROOT/'build/qa/benchmark.json'
config.parent.mkdir(parents=True,exist_ok=True)
config.write_bytes((ROOT/'settings.json').read_bytes())
user=ctypes.windll.user32
parser=argparse.ArgumentParser(description='Measure idle and moving cursor CPU/RSS for a release build.')
parser.add_argument('--binary',type=Path,default=ROOT/'target/release/CursorTrail.exe')
args=parser.parse_args()
native=[str(args.binary.resolve()),'--settings-path',str(config),'--quit-after','13']
results=[]
for name,command in [('Rust / Direct2D',native)]:
    process=subprocess.Popen(command,cwd=ROOT,stdout=subprocess.DEVNULL,stderr=subprocess.PIPE)
    p=psutil.Process(process.pid)
    try:
        user.SetCursorPos(200,200);time.sleep(2)
        def cpu():
            times=p.cpu_times();return times.user+times.system
        begin=cpu();start=time.perf_counter();time.sleep(3)
        idle=(cpu()-begin)/(time.perf_counter()-start)*100
        begin=cpu();start=time.perf_counter();frames=0
        while time.perf_counter()-start<4:
            elapsed=time.perf_counter()-start
            user.SetCursorPos(int(220+140*math.cos(elapsed*4)),int(400+160*math.sin(elapsed*6)))
            frames+=1;time.sleep(1/240)
        active=(cpu()-begin)/(time.perf_counter()-start)*100
        result={'app':name,'idle_one_core_percent':round(idle,2),'moving_one_core_percent':round(active,2),'working_set_MiB':round(p.memory_info().rss/1048576,1),'pointer_updates':frames}
        results.append(result);print(json.dumps(result),flush=True)
        process.wait(timeout=10)
        assert process.returncode==0
    finally:
        if process.poll() is None:process.terminate()
(ROOT/'build/qa/benchmark-results.json').write_text(json.dumps(results,indent=2))
