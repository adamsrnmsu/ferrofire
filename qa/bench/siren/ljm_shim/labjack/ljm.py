"""A software LabJack for pybennu-siren (ours, MIT-style: written for this bench, not copied from LabJack or bennu).

Siren's labjack_t4 device does `from labjack import ljm` and calls openS, eReadName, eWriteName, eStreamStop, getHandleInfo and close.
This module answers those from files in $LJM_SHIM_DIR, so a test in another process plays the wires: it writes an input pin
(AIN0, FIO6) as a file holding the volts or 0/1, and reads what Siren drove on an output pin (DAC0, DAC1, FIO4) from `writes.log`
(`unix_ns pin value`, one line per eWriteName). Real LJM demo mode is in-process only, so no outside test can drive its inputs.
"""
import os
import sys
import time

ljm = sys.modules[__name__]  # labjack_t4.py spells its error `ljm.ljm.LJMError`
_dir = os.environ.get("LJM_SHIM_DIR", "/tmp/hil")


class LJMError(Exception):
    pass


def openS(device_type, connection, identifier):
    return 1


def getHandleInfo(handle):
    return (4, 1, 0, 0, 0, 0)


def eStreamStop(handle):
    pass


def close(handle):
    pass


def eReadName(handle, name):
    try:
        with open(f"{_dir}/{name}") as f:
            return float(f.read())
    except (FileNotFoundError, ValueError):
        return 0.0  # an unwired pin reads 0 V (the SOAP rig pulls FIO6 down with 1 kOhm)


def eWriteName(handle, name, value):
    with open(f"{_dir}/writes.log", "a") as f:
        f.write(f"{time.time_ns()} {name} {value}\n")
