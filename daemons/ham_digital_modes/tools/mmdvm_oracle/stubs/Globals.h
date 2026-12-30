// SPDX-License-Identifier: GPL-2.0-or-later
// Test-only stand-in for MMDVM's hardware layer. See ../README.md.
#pragma once
#include "Config.h"
#include "stm32f4xx.h"
#include "arm_math.h"

enum MMDVM_STATE { STATE_IDLE = 0, STATE_DSTAR = 1, STATE_DMR = 2, STATE_YSF = 3, STATE_P25 = 4, STATE_NXDN = 5 };

#include "SerialPort.h"
#include "DStarRX.h"
#include "DStarTX.h"
#include "YSFRX.h"
#include "YSFTX.h"
#include "DMRDMOTX.h"
#include "DMRDMORX.h"
#include "P25RX.h"
#include "P25TX.h"
#include "NXDNRX.h"
#include "NXDNTX.h"
#include "IO.h"
#include "Debug.h"

const uint16_t TX_BUFFER_LEN = 4000U;

extern bool m_tx;
extern bool m_duplex;
extern CSerialPort serial;
extern CIO io;
