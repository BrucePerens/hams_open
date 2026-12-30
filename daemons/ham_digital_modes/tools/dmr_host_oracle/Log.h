// SPDX-License-Identifier: GPL-2.0-or-later
// Test-only stand-in for MMDVMHost's logging: nothing is logged.
#pragma once
inline void LogDebug(const char*, ...) {}
inline void LogMessage(const char*, ...) {}
inline void LogInfo(const char*, ...) {}
inline void LogWarning(const char*, ...) {}
inline void LogError(const char*, ...) {}
inline void LogFatal(const char*, ...) {}
inline void Log(unsigned int, const char*, ...) {}
