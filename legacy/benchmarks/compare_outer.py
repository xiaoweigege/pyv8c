"""串行交替五轮；父进程观测自己创建的进程，不改性能基线。"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import statistics
import subprocess
import time
import zipfile
import queue
import threading
import psutil


def main():
    parser=argparse.ArgumentParser()
    parser.add_argument('--python',type=Path,required=True)
    parser.add_argument('--pyo3-python',type=Path,required=True)
    parser.add_argument('--baseline-wheel',type=Path,required=True)
    parser.add_argument('--baseline-library',type=Path,required=True)
    parser.add_argument('--output',type=Path,required=True)
    args=parser.parse_args()
    directory=args.output.resolve().parent
    baseline=directory/'ctypes-baseline-site'
    with zipfile.ZipFile(args.baseline_wheel) as archive:archive.extractall(baseline)
    env=os.environ.copy()
    for key in ('PYTHONPATH','PYV8C_RUNTIME_LIBRARY'):env.pop(key,None)
    records=[]
    for round in range(5):
        for label in (('ctypes','pyo3') if round%2==0 else ('pyo3','ctypes')):
            childenv=env.copy()
            interpreter=args.python if label=='ctypes' else args.pyo3_python
            if label=='ctypes':
                childenv['PYTHONPATH']=str(baseline)
                childenv['PYV8C_RUNTIME_LIBRARY']=str(args.baseline_library.resolve())
            output=directory/f'outer-{round}-{label}.json'
            process=subprocess.Popen([str(interpreter.resolve()),str(Path(__file__).with_name('benchmark_outer.py')),
                '--output',str(output),'--label',label,'--rounds','1','--resource-handshake'],env=childenv,stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True)
            stages=queue.Queue()
            def read_stages():
                for line in process.stdout:stages.put(line.strip())
            reader=threading.Thread(target=read_stages);reader.start()
            observed=psutil.Process(process.pid)
            peak=dict(private=0,threads=0,handles=0)
            stage_samples={}
            deadline=time.monotonic()+30
            while process.poll() is None:
                if time.monotonic()>deadline:
                    subprocess.run(['taskkill','/PID',str(process.pid),'/T','/F'],timeout=10,check=True)
                    raise TimeoutError('benchmark timed out')
                try:
                    # Windows venv python.exe may be a small launcher process;
                    # include its actual interpreter descendants, not launcher-only metrics.
                    processes=[observed]+observed.children(recursive=True)
                    snapshot={key:0 for key in peak}
                    for item in processes:
                        try:
                            snapshot['private']+=item.memory_info().private
                            snapshot['threads']+=item.num_threads()
                            snapshot['handles']+=item.num_handles()
                        except psutil.NoSuchProcess:pass
                    for key in peak:peak[key]=max(peak[key],snapshot[key])
                    try:stage=stages.get_nowait()
                    except queue.Empty:stage=None
                    if stage is not None:
                        stage_samples[stage]=snapshot
                        process.stdin.write('\n');process.stdin.flush()
                except psutil.NoSuchProcess:break
                time.sleep(.005)
            reader.join(timeout=5)
            stderr=process.stderr.read()
            if process.returncode:raise RuntimeError(stderr)
            record=json.loads(output.read_text());record.update(round=round,peak=peak,stages=stage_samples,exitcode=process.returncode)
            records.append(record)
    summary={}
    for label in ('ctypes','pyo3'):
        values=[r for r in records if r['label']==label]
        metrics={'import':[r['import_seconds'] for r in values]}
        for key in values[0]['samples'][0]:metrics[key]=[r['samples'][0][key] for r in values]
        summary[label]={key:dict(median=statistics.median(v),minimum=min(v),maximum=max(v)) for key,v in metrics.items()}
    args.output.write_text(json.dumps(dict(schema=1,passed=True,records=records,summary=summary,
        baseline_wheel_sha256=hashlib.sha256(args.baseline_wheel.read_bytes()).hexdigest(),
        baseline_library_sha256=hashlib.sha256(args.baseline_library.read_bytes()).hexdigest()),indent=2),encoding='utf-8')


if __name__=='__main__':main()
