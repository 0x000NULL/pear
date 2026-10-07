# SPDX-License-Identifier: MIT
# Pear test ROM "cart": the gamecard command path after boot (BlocksDS).
NAME		:= cart
GAME_TITLE	:= Pear cart
GAME_SUBTITLE	:= Pear test ROM
GAME_AUTHOR	:= github.com/0x000NULL/pear
INCLUDEDIRS	:= common
# pattern.bin: byte i = (i*7 + (i>>8)*13) AND FFh, 8K (the file the ROM reads back)
NITROFSDIR	:= nitrofs
export BLOCKSDS ?= /opt/wonderful/thirdparty/blocksds/core
include $(BLOCKSDS)/sys/default_makefiles/rom_arm9/Makefile
