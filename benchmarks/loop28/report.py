"""Repeat the paired audit using the previous control-flow study as baseline."""
from pathlib import Path
import sys

base = Path(__file__).resolve().parent
sys.path.insert(0, str(base.parent))
from control import report

if __name__ == '__main__':
    report.base = base
    report.main('cf', {'sixth': base.parent/'cf'/'sixth.csv', 'seventh':base.parent/'seventh'/'replay.csv'})
