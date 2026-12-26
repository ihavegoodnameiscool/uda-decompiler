"""Include single-pass blocks in the standard eight-matrix listing audit."""
from pathlib import Path
import sys

base = Path(__file__).resolve().parent
sys.path.insert(0, str(base.parent))
from control import listings

if __name__ == '__main__':
    listings.base = base
    listings.patterns['single_pass'] = r'^\s*\} while \(0\);'
    listings.main(8)
