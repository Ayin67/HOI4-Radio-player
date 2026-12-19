#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""Generate an ORIGINAL, synthetic demo library for Aero Music Round-4 UI review.

Everything here is procedurally synthesised by this script (audio, abstract
artwork, album/track names and lyrics). No real recording, third-party cover,
existing lyric or trademark is used. Output is written to an ignored `.tmp`
directory and is NOT shipped in the application package.

Usage: py -3 scripts/round4/gen_demo_library.py [--out DIR]
Needs: numpy, Pillow, ffmpeg at D:\\Program Files\\ffmpeg\\bin\\ffmpeg.exe (or AERO_FFMPEG).
"""
from __future__ import annotations
import argparse, math, os, random, subprocess, sys, wave
from pathlib import Path
import numpy as np
from PIL import Image, ImageDraw, ImageFont, ImageFilter

ROOT = Path(__file__).resolve().parents[2]
SR = 44100
FFMPEG = os.environ.get("AERO_FFMPEG", r"D:\Program Files\ffmpeg\bin\ffmpeg.exe")

INK = "#211F1C"; CREAM = "#F3EAD3"; MOON = "#F7F2E7"; PAPER = "#E8DFCC"; BLUEWHITE = "#DCE7EA"
RED = "#A6402D"; CINNABAR = "#B33B2C"; WINE = "#7A2B25"; GOLD = "#C49A52"; OLDGOLD = "#D2B16B"; DARKGOLD = "#866733"
STEEL = "#536B78"; MIST = "#8FA9B4"; PRUSSIAN = "#2D4E60"; NAVY = "#1D3442"; OLIVE = "#7C8A70"; SAND = "#CBB89A"

ALBUMS = [
  dict(key="night", title="夜航手册", artist="航迹频率", year=2026, genre="氛围电子", c1=NAVY, c2=RED, c3=CREAM, c4=GOLD,
       cover_title=["夜航", "手册"], cover_latin="NIGHT ORBIT MANUAL", cover_no="A-01",
       tracks=[
         dict(title="发射窗口（序曲）", dur=64, bpm=92, root=45, scale=[0,3,7,10,12,15,14], style="ambient", seed=11, lrc=None),
         dict(title="凌晨两点的电报", dur=78, bpm=96, root=41, scale=[0,3,5,7,10,12,15,14], style="ambient", seed=12, lrc="telegraph"),
         dict(title="同步轨道", dur=72, bpm=108, root=48, scale=[0,3,7,10,12,15,17,14], style="electronic", seed=13, lrc="orbit"),
         dict(title="深空回声", dur=60, bpm=84, root=43, scale=[0,4,7,11,12,14,16,19], style="ambient", seed=14, lrc="echo"),
       ]),
  dict(key="morning", title="晨光切片", artist="顾北", year=2025, genre="独立流行", c1=PAPER, c2=GOLD, c3=RED, c4=PRUSSIAN,
       cover_title=["晨光", "切片"], cover_latin="SLICES OF DAYBREAK", cover_no="B-02",
       tracks=[
         dict(title="六点零七分的海", dur=62, bpm=100, root=50, scale=[0,2,4,7,9,12,14,16], style="pop", seed=21, lrc="sea"),
         dict(title="晨间轨道", dur=56, bpm=112, root=53, scale=[0,2,4,7,9,12,14,16], style="pop", seed=22, lrc="morning"),
         dict(title="把窗户打开", dur=50, bpm=104, root=48, scale=[0,2,3,7,9,12,14,15], style="folkpop", seed=23, lrc="window"),
       ]),
  dict(key="etude", title="钢青练习曲", artist="池砚", year=2024, genre="古典钢琴", c1=STEEL, c2=MIST, c3=CREAM, c4=NAVY,
       cover_title=["钢青", "练习曲"], cover_latin="STEEL BLUE ÉTUDES", cover_no="C-03",
       tracks=[
         dict(title="第一练习曲·雨", dur=68, bpm=76, root=48, scale=[0,2,4,5,7,9,11,12,14,16], style="piano", seed=31, lrc=None),
         dict(title="第二练习曲·雾", dur=58, bpm=68, root=46, scale=[0,2,3,5,7,8,10,12,14,15], style="piano", seed=32, lrc=None),
         dict(title="第三练习曲·灯塔", dur=72, bpm=80, root=45, scale=[0,2,4,5,7,9,11,12,14,16], style="piano", seed=33, lrc=None),
       ]),
  dict(key="gold", title="旧金时代", artist="南方电报局", year=2023, genre="复古放克", c1=OLDGOLD, c2=INK, c3=CREAM, c4=WINE,
       cover_title=["旧金", "时代"], cover_latin="THE OLD GOLD HOURS", cover_no="D-04",
       tracks=[
         dict(title="霓虹售票厅", dur=66, bpm=106, root=45, scale=[0,3,5,6,7,10,12,15,17], style="funk", seed=41, lrc="ticket"),
         dict(title="午夜有轨电车", dur=61, bpm=98, root=43, scale=[0,3,5,7,10,12,14,15,17], style="funk", seed=42, lrc=None),
         dict(title="褪色的舞厅", dur=70, bpm=102, root=46, scale=[0,2,3,5,7,9,10,12,14,15], style="funk", seed=43, lrc="ballroom"),
       ]),
  dict(key="salt", title="盐与星图", artist="引力诗社", year=2022, genre="民谣", c1=BLUEWHITE, c2=INK, c3=RED, c4=OLIVE,
       cover_title=["盐与", "星图"], cover_latin="SALT & STAR CHARTS", cover_no="E-05",
       tracks=[
         dict(title="盐湖公路", dur=64, bpm=88, root=45, scale=[0,2,4,5,7,9,12,14,16], style="folk", seed=51, lrc="saltroad"),
         dict(title="给航海者的信", dur=69, bpm=82, root=50, scale=[0,2,4,5,7,9,11,12,14,16], style="folk", seed=52, lrc="letter"),
       ]),
  dict(key="loworbit", title="低轨信号", artist="Mono Lighthouse", year=2026, genre="合成器", c1=INK, c2=RED, c3=CREAM, c4=STEEL,
       cover_title=["低轨", "信号"], cover_latin="LOW ORBIT SIGNALS", cover_no="F-06",
       tracks=[
         dict(title="Low Orbit Lullaby", dur=60, bpm=90, root=45, scale=[0,3,7,10,12,15,17,14], style="electronic", seed=61, lrc="lullaby"),
         dict(title="Carrier Wave", dur=57, bpm=116, root=41, scale=[0,3,5,7,10,12,15,14], style="electronic", seed=62, lrc="carrier"),
       ]),
]

LYRICS = {
 "telegraph": [("接收机亮着微弱的绿灯", "The receiver glows a faint green"),("北纬三十一度的雪落在窗台", "Snow at thirty-one degrees north rests on the sill"),("有人把沉默译成滴答的暗号", "Someone translates silence into ticking code"),("沿着电离层寄给未眠的人", "Sent along the ionosphere to those still awake"),("凌晨两点 世界调低了音量", "Two in the morning, the world turns its volume down"),("我的频率只对你开放", "My frequency opens only for you"),("如果你听见 请回一声晚安", "If you can hear it, answer goodnight"),("让所有的距离 都有回声", "So every distance has an echo")],
 "orbit": [("倒数三秒 松开地面的手", "Three seconds to go, let go of the ground"),("云层在脚下折成一封信", "The clouds beneath fold into a letter"),("我把重力调成静音", "I turn gravity to mute"),("沿着你画好的弧线旅行", "Travelling along the arc you drew"),("同步轨道 晨昏线在旋转", "Geostationary orbit, the terminator turns"),("一千次日落 一次也没看完", "A thousand sunsets, not one seen to the end"),("如果夜太长 就抬头看看", "If the night runs long, look up"),("我正经过 你的窗", "I'm passing by your window")],
 "echo": [("最深的地方没有声音", "In the deepest place there is no sound"),("只有光 走了很多年才抵达", "Only light, arriving after many years"),("我们对着黑暗喊出名字", "We call our names into the dark"),("宇宙轻轻把它还回来", "And the universe gently sends them back"),("这是深空的回声", "This is the deep-space echo"),("比告别慢一点 比思念长一点", "Slower than goodbye, longer than longing"),("请记得 你曾经发出过光", "Remember: you once gave out light")],
 "sea": [("六点零七分 潮水刚刚醒来", "At seven minutes past six, the tide just wakes"),("你把白色衬衫的袖口卷起来", "You roll up the cuffs of your white shirt"),("远处的船 像一句没说完的话", "A distant boat, like a sentence left unfinished"),("停在蓝与更蓝之间", "Pausing between blue and deeper blue"),("我收集晨光的切片", "I collect slices of daybreak"),("夹进今天的日记里面", "And tuck them into today's diary"),("如果今天只做一件事", "If we do only one thing today"),("就和你一起 把海看完", "Let it be watching the sea with you")],
 "morning": [("闹钟还没有响 我先醒", "The alarm hasn't rung, I wake up first"),("窗帘缝里漏进一小块晴", "A little square of clear sky leaks through the curtain"),("地铁会准时 你可不可以慢一点", "The metro will be on time — could you slow down a little"),("让咖啡的香气多留一遍", "Let the coffee aroma stay one more round"),("搭上晨间轨道 城市向后退", "Boarding the morning orbit, the city falls behind"),("所有新的故事 都从这里追", "Every new story starts chasing from here"),("今天不必完美 只要出发", "Today needn't be perfect, only begin"),("阳光会替你 按下降落键", "The sunlight will press the landing key for you")],
 "window": [("把窗户打开 让风进来", "Open the window, let the wind come in"),("把昨天的灰尘 轻轻拍一拍", "Give yesterday's dust a gentle pat"),("楼下的猫 打了个长长的哈欠", "The cat downstairs lets out a long yawn"),("世界还没有 催我交卷", "The world isn't rushing me for answers yet"),("把窗户打开 让光进来", "Open the window, let the light come in"),("晾一件还带着肥皂味的期待", "Hang out some soap-scented anticipation"),("如果生活是一场即兴演出", "If life is an improvised show"),("今天我就随便 唱个痛快", "Today I'll just sing it out, freely")],
 "ticket": [("霓虹售票厅 只卖单程票", "The neon ticket hall sells one-way fares only"),("目的地写着 某个星期五的夜里", "Destination: a certain Friday night"),("铜管一响 鞋跟跟着摇", "Brass rings out, heels start to sway"),("旧唱片的噪点 是最贵的特效", "Vinyl crackle is the most expensive effect"),("慢一点 再慢一点", "Slow it down, a little slower"),("让萨克斯风替我们说再见", "Let the saxophone say goodbye for us"),("这场夜车 不准时也没关系", "This night train needn't be on time"),("反正天亮以前 都算昨天", "Before dawn, it all still counts as yesterday")],
 "ballroom": [("舞池的灯 转得像旧时光", "The dance-floor lights spin like old times"),("一面镜子 记住了谁的模样", "A mirror remembers somebody's face"),("留声机有一点跑调", "The gramophone runs a little off-key"),("我们跳错了 也假装很擅长", "We step wrong and pretend we're experts"),("褪色的舞厅 还在等一首歌", "The faded ballroom still waits for a song"),("等一双舞鞋 把地板叫醒", "For a pair of dancing shoes to wake the floor"),("散场以后 请不要关灯", "After the last dance, please leave the lights on"),("让旧金在这里 再亮几分钟", "Let the old gold shine here a few minutes more")],
 "saltroad": [("盐湖把天空 对折了一遍", "Salt flats fold the sky over once"),("我开车经过 没有留下纪念", "I drive past, leaving no souvenir"),("副驾放着 一袋橘子和地图", "Oranges and a map ride in the passenger seat"),("后视镜里 是越来越小的你", "In the mirror, you grow smaller and smaller"),("沿着这条盐湖公路", "Along this salt-lake highway"),("风把远方吹得很白很白", "The wind blows the distance white, so white"),("如果绕地球一圈", "If I go all the way around the earth"),("我会在第一行诗里 和你重逢", "I'll meet you again in the first line of a poem")],
 "letter": [("亲爱的航海者 见字如面", "Dear navigator, may these words find you well"),("今晚的星图 借你当作罗盘", "Borrow tonight's star chart as your compass"),("不必害怕 迷路这件事", "Don't be afraid of getting lost"),("每颗偏航的星 都有名字", "Every drifting star already has a name"),("风浪不问归期", "Waves don't ask when you'll return"),("灯塔只负责 站在原地", "The lighthouse only has to stand its ground"),("等你写完这一封长信", "When you finish this long letter"),("整个海面 都会是回音", "The whole sea will be your reply")],
 "lullaby": [("Close your eyes, the station's quiet now", "闭上眼吧，空间站已经安静"),("Every window holds a sleeping cloud", "每扇舷窗都抱着一朵熟睡的云"),("Low orbit lullaby, let the engines hum", "低轨摇篮曲，让引擎低声哼唱"),("Count the stars instead of sheep", "数一数星星，代替数羊"),("Gravity is only a rumor here", "在这里，引力只是一则传闻"),("You are weightless, you are home", "你正失重，也正回到归处"),("I will keep the beacon on", "我会让信标一直亮着"),("Until the morning calls you back", "直到晨光唤你回来")],
 "carrier": [("Turn the dial, find the carrier wave", "旋转旋钮，寻找载波"),("A steady tone across the static sea", "稳定的音调穿过静电之海"),("Every heartbeat is a signal sent", "每次心跳都是一条发出的信号"),("Looking for the one receiver tuned to me", "寻找唯一的接收机，调到我的频率"),("Hold on, hold on", "握紧，别放手"),("Even silence has a frequency", "连沉默都有自己的频率"),("When the city falls asleep", "等城市沉入睡眠"),("I'll be broadcasting for you", "我会一直为你播送")],
}


def midi(n): return 440.0 * 2 ** ((n - 69) / 12.0)


def synth_track(t: dict, seed_style: str) -> np.ndarray:
    rng = random.Random(t["seed"])
    dur = t["dur"]; bpm = t["bpm"]; beat = 60.0 / bpm; bars = int(math.ceil(dur / (4 * beat)))
    n = int(SR * dur) + 2048
    L = np.zeros(n, dtype=np.float32); R = np.zeros(n, dtype=np.float32)
    style = t["style"]; root = t["root"]; scale = t["scale"]
    progressions = {
      "ambient": [[0,-4,-7,-2],[0,-5,-3,-7],[0,3,-2,-5],[0,-4,-7,-9]],
      "electronic": [[0,-3,-5,-2],[0,3,5,-2],[0,-4,-7,-5],[0,3,-2,-7]],
      "pop": [[0,4,5,2],[0,-3,-5,-2],[0,4,2,-3],[0,5,4,2]],
      "folkpop": [[0,4,-3,-5],[0,2,-3,-5],[0,4,-3,-2],[0,2,-3,-5]],
      "piano": [[0,-2,-5,-3],[0,3,-2,-5],[0,-2,-7,-5],[0,3,-5,-2]],
      "funk": [[0,3,5,2],[0,3,5,6],[0,3,-2,2],[0,6,5,2]],
      "folk": [[0,4,2,-3],[0,4,-3,-5],[0,2,-3,-5],[0,4,5,2]],
    }
    prog = progressions.get(style, progressions["ambient"])
    bar_len = 4 * beat

    def add(signal, start_s, pan=0.0):
        i = int(start_s * SR)
        if i >= n or i < 0: return
        m = min(len(signal), n - i)
        L[i:i+m] += signal[:m] * (0.5 - 0.35 * pan)
        R[i:i+m] += signal[:m] * (0.5 + 0.35 * pan)

    def f_pad(deg, dur_s, bright=4):
        m = int(dur_s * SR); tt = np.arange(m) / SR
        hz = midi(root + 12 + deg)
        out = np.zeros(m, dtype=np.float32)
        for k, a in [(1,1.0),(2,0.28),(3,0.12),(4,0.05)][:bright]:
            det = 1.0 + rng.uniform(-0.0025, 0.0025)
            out += (a * np.sin(2*np.pi*hz*det*tt + rng.random()*6.28)).astype(np.float32)
        env = np.minimum(1, tt/0.7) * np.minimum(1, (dur_s - tt)/0.9)
        trem = 0.82 + 0.18*np.sin(2*np.pi*(0.11+rng.random()*0.08)*tt + rng.random()*6.28)
        return out * env * trem * 0.085

    def f_pluck(hz, dur_s=1.2, kind="pluck"):
        m = int(dur_s * SR); tt = np.arange(m) / SR
        if kind == "piano":
            env = (1-np.exp(-tt/0.004)) * np.exp(-tt/0.68) * (1 + 0.22*np.exp(-tt/0.05)*np.sin(2*np.pi*5.2*tt))
            out = np.zeros(m, np.float32)
            for k,a in [(1,1.0),(2,0.52),(3,0.22),(4,0.11),(5,0.06),(6,0.025)]:
                inh = k*(1+0.00035*k*k)
                out += (a*np.sin(2*np.pi*hz*inh*tt+0.25*k)).astype(np.float32)*np.exp(-tt*(0.6+0.45*k))
            return out*env*0.23
        if kind == "bell":
            env = (1-np.exp(-tt/0.007))*np.exp(-tt/(dur_s*0.38))
            out = np.zeros(m,np.float32)
            for ratio,a in [(1,1.0),(2.0,0.42),(3.01,0.22),(4.2,0.12),(5.43,0.06)]:
                out += (a*np.sin(2*np.pi*hz*ratio*tt)).astype(np.float32)*np.exp(-tt*(1.2+ratio*0.9))
            return out*env*0.18
        if kind == "guitar":
            env=(1-np.exp(-tt/0.006))*np.exp(-tt/0.55)*np.minimum(1,(dur_s-tt)/0.04)
            out=np.zeros(m,np.float32)
            for k,a in [(1,1.0),(2,0.45),(3,0.2),(4,0.09),(5,0.05)]:
                out += (a*np.sin(2*np.pi*hz*k*tt + 0.15*k*k)).astype(np.float32)
            return out*env*0.22
        if kind == "reed":
            env=(1-np.exp(-tt/0.023))*np.exp(-tt/0.22)
            out = np.sin(2*np.pi*hz*tt) + 0.48*np.sin(2*np.pi*hz*2*tt)+0.25*np.sin(2*np.pi*hz*3*tt)+0.1*np.sin(2*np.pi*hz*4*tt)
            vib = 1 + 0.01*np.sin(2*np.pi*4.8*tt)
            return (out*env*vib*0.15).astype(np.float32)
        env = (1-np.exp(-tt/0.005))*np.exp(-tt/(dur_s*0.4))
        out=(np.sin(2*np.pi*hz*tt)+0.35*np.sin(2*np.pi*2*hz*tt)+0.15*np.sin(2*np.pi*3*hz*tt)).astype(np.float32)
        return out*env*0.17

    def f_bass(hz, dur_s, drive=1.0):
        m = int(dur_s*SR); tt = np.arange(m)/SR
        env = np.minimum(1,tt/0.012) * np.maximum(0, np.minimum(1,(dur_s-tt)/0.12))
        phase = 2*np.pi*hz*tt
        out = np.sin(phase)+0.33*drive*np.sin(2*phase)+0.12*drive*np.sin(3*phase)
        return (out*env*0.19).astype(np.float32)

    def f_noise(dur_s, decay, lowpass=0.2):
        m=int(dur_s*SR); x=np.array([rng.uniform(-1,1) for _ in range(m)],dtype=np.float32)
        if lowpass < 0.5: x=np.convolve(x,np.ones(int(1/lowpass))/int(1/lowpass),mode="same").astype(np.float32)
        tt=np.arange(m)/SR
        return x*np.exp(-tt/max(0.001,decay)).astype(np.float32)

    for bar in range(bars):
        start = bar * bar_len
        if start >= dur: break
        chord = prog[bar % len(prog)]
        # Pads for all styles (short in pop/funk, long in ambient)
        pad_gain = {"ambient":1.28,"electronic":0.86,"pop":0.62,"folkpop":0.58,"piano":0.0,"funk":0.42,"folk":0.65}.get(style,0.8)
        if pad_gain > 0:
            for idx,deg in enumerate(chord[:3] if style in ("pop","funk") else chord):
                sig=f_pad(deg, bar_len*1.04, bright=3 if style in ("pop","funk") else 4)
                add(sig*pad_gain, start + idx*0.012, pan=(-0.6 if idx%2==0 else 0.6))
        # Bass
        if style in ("ambient","electronic","pop","funk","folkpop"):
            if style == "funk":
                for off,ln in [(0,0.42),(0.75,0.25),(1.5,0.35),(2.0,0.33),(2.75,0.5),(3.5,0.32)]:
                    add(f_bass(midi(root-12+chord[0]+(12 if off in (1.5,2.75) else 0)), beat*ln, drive=1.6), start+beat*off)
            else:
                add(f_bass(midi(root-12+chord[0]), bar_len*0.92, drive=0.8 if style!="electronic" else 1.3), start)
                if style == "pop": add(f_bass(midi(root-12+chord[0]), beat*0.8), start+beat*2.5)
        if style == "piano":
            # left hand broken chords
            for j in range(8):
                deg = chord[j % 4] - (12 if j in (0,4) else 0)
                add(f_pluck(midi(root-12+deg), 2.1, "piano"), start+j*beat*0.5, pan=-0.25+0.07*j)
            # right hand arpeggio with gentler envelope
            for j in range(8):
                deg = chord[j%3] + scale[(j*3 + bar)%len(scale)] + 12
                add(f_pluck(midi(root+deg), 1.5, "piano"), start+j*beat*0.5, pan=0.3-0.05*j)
            if bar%4==3:
                deg=chord[1]+12+scale[-2]
                add(f_pluck(midi(root+deg), 2.2, "piano"), start+bar_len-beat*0.5)
        elif style == "folk":
            # finger-picked guitar pattern
            pattern=[0,2,1,3,2,1,3,2]
            for j,idx in enumerate(pattern):
                deg = chord[idx%4] + (12 if idx>=2 else 0)
                add(f_pluck(midi(root+deg), 1.4, "guitar"), start+j*beat*0.5, pan=-0.2+0.06*j)
            if bar>=2:
                for j in range(4):
                    deg=chord[j%4]+12+scale[(j+bar)%len(scale)]
                    sig=f_pluck(midi(root+deg),1.5,"bell")
                    add(sig*0.62, start+j*beat, pan=0.35*np.sin(j))
        elif style in ("pop","folkpop"):
            arpsteps = 8
            for j in range(arpsteps):
                deg = chord[j%4] + 12 + scale[(j + bar*2)%len(scale)]
                sig=f_pluck(midi(root+deg), 0.95 if style=="folkpop" else 1.25, "guitar" if style=="folkpop" else "bell")
                add(sig*(0.72 if style=="folkpop" else 0.67), start+j*beat*0.5, pan=0.38*math.sin(j*1.3))
            if bar%4 in (1,3):
                for j in range(4):
                    deg = chord[j%3] + 24 + scale[(j+bar)%len(scale)]
                    add(f_pluck(midi(root+deg),1.1,"bell")*0.34, start+j*beat, pan=0.5*(-1)**j)
        elif style in ("electronic","ambient"):
            step = 0.25 if style == "electronic" else 0.5
            cnt = int(round(bar_len/step/beat))
            for j in range(cnt):
                if style=="ambient" and (j+bar)%3==0: continue
                idx=(j*2+bar)%len(scale)
                deg = chord[j%3] + 12 + scale[idx] + (12 if style=="electronic" and j%8 in (3,6) else 0)
                sig=f_pluck(midi(root+deg), 1.05 if style=="electronic" else 2.6, "pluck" if style=="electronic" else "bell")
                add(sig*(0.62 if style=="electronic" else 0.8), start + j*step*(beat/ (0.5 if style=="ambient" else 0.5)) *0.5 if False else start+j*step, pan=0.62*np.sin(j*0.9+bar))
            if style=="electronic" and bar>=1:
                for j in range(4):
                    add(f_pluck(midi(root+chord[j%3]+24),0.8,"bell")*0.26,start+j*beat+beat*0.5,pan=0.4*(-1)**j)
        elif style == "funk":
            for j in range(8):
                hz = midi(root+12+chord[j%3]+scale[(j*2+bar)%len(scale)]+(12 if j%4==2 else 0))
                add(f_pluck(hz, 0.45, "reed"), start+j*beat*0.5, pan=0.5*math.sin(j*1.7+bar))
            if bar>=4:
                for j in range(4):
                    add(f_pluck(midi(root+24+chord[0]+scale[(bar+j)%len(scale)]),0.7,"reed")*0.7,start+j*beat+beat*0.25,pan=-0.3)
        # Drums / percussion
        if style in ("pop","electronic","funk","folkpop"):
            kick_count=4 if style in ("pop","electronic","funk") else 2
            for j in range(kick_count):
                m=int(0.24*SR); tt=np.arange(m)/SR
                freq=48+80*np.exp(-tt*28)
                phase=2*np.pi*np.cumsum(freq)/SR
                kick=(np.sin(phase)*np.exp(-tt*17)*0.34).astype(np.float32)
                pos=start+j*beat*(1 if style!="folkpop" else 2)
                if style=="funk": pos=start+[0,1.0,1.5,2.5,3.0][j%5]*beat
                add(kick,pos)
            if style in ("pop","electronic","funk") and bar>=1:
                for j in range(2):
                    snare=f_noise(0.18,0.055,0.16)
                    add(snare*0.31, start+(j*2+1)*beat, pan=0.05)
                for j in range(8):
                    hat=f_noise(0.06,0.018,0.55)
                    add(hat*(0.105 if j%2 else 0.07), start+j*beat*0.5, pan=0.3 if j%2 else -0.3)
        if style == "funk":
            for j in range(16):
                if j%4 in (2,3): continue
                add(f_noise(0.04,0.012,0.7)*rng.uniform(0.018,0.05), start+j*beat*0.25, pan=rng.uniform(-0.5,0.5))
        if style == "ambient":
            # sparse bell accents + soft heartbeat pulse
            for j in range(4):
                if rng.random()<0.6:
                    add(f_pluck(midi(root+24+chord[0]+rng.choice(scale)),3.2,"bell")*0.55,start+j*beat,pan=rng.uniform(-0.6,0.6))
            m=int(0.5*SR); tt=np.arange(m)/SR
            add((np.sin(2*np.pi*46*tt)*np.exp(-tt*8)*0.23).astype(np.float32),start+0.12)
    # gentle analog-ish tape noise / air for warmth (very low)
    if style in ("ambient","funk","piano"):
        noise=np.array([rng.gauss(0,1) for _ in range(n)],dtype=np.float32)
        noise=np.convolve(noise,np.ones(24)/24,mode="same")
        L+=noise*0.018*(1 if style=="funk" else 0.55); R+=np.roll(noise,17)*0.018*(1 if style=="funk" else 0.55)
    peak=max(float(np.max(np.abs(L))),float(np.max(np.abs(R))),1e-6)
    gain=0.62/peak
    L*=gain; R*=gain
    # short fades
    fi=int(SR*0.03); fo=int(SR*1.6)
    L[:fi]*=np.linspace(0,1,fi); R[:fi]*=np.linspace(0,1,fi)
    L[-fo:]*=np.linspace(1,0,fo); R[-fo:]*=np.linspace(1,0,fo)
    stereo=np.stack([L[:int(SR*dur)],R[:int(SR*dur)]],axis=1)
    return np.clip(stereo,-1,1)


def write_wav(path: Path, data: np.ndarray):
    pcm=(data*32767).astype(np.int16)
    with wave.open(str(path),"wb") as w:
        w.setnchannels(2); w.setsampwidth(2); w.setframerate(SR); w.writeframes(pcm.tobytes())


def font(path, size): return ImageFont.truetype(path, size)


def draw_cover(album: dict, out: Path):
    S=1280
    im=Image.new("RGB",(S,S),album["c1"]); d=ImageDraw.Draw(im)
    key=album["key"]; c1,c2,c3,c4=album["c1"],album["c2"],album["c3"],album["c4"]
    imp=r"C:\Windows\Fonts\impact.ttf"; bhn=r"C:\Windows\Fonts\bahnschrift.ttf"; mono=r"C:\Windows\Fonts\consola.ttf"; cn=r"C:\Windows\Fonts\msyhbd.ttc"
    def text(xy,s,f,fill,anchor="la",stroke=0,stroke_fill=None): d.text(xy,s,font=f,fill=fill,anchor=anchor,stroke_width=stroke,stroke_fill=stroke_fill)
    if key=="night":
        d.rectangle([0,0,S,150],fill=c3); text((48,22),"AERO ARCHIVE   /   TRANSMISSION 01",font(mono,40),INK); text((S-48,22),"2026",font(mono,40),INK,anchor="ra")
        # large red planet
        d.ellipse([140,270,830,960],fill=RED)
        d.rectangle([0,0,0,0],fill=NAVY)
        # orbital ellipses cream via lines on overlay
        ov=Image.new("RGBA",(S*2,S*2),(0,0,0,0)); od=ImageDraw.Draw(ov)
        for k,ang in enumerate([-24,18,68]):
            box=[24,190,860,1040]
            tmp=Image.new("RGBA",(S*2,S*2),(0,0,0,0)); td=ImageDraw.Draw(tmp)
            td.ellipse(box,outline=CREAM if k!=1 else OLDGOLD,width=8)
            tmp=tmp.rotate(ang,resample=Image.BICUBIC,center=(S,S)); ov=Image.alpha_composite(ov,tmp)
        im.paste(ov.resize((S,S),Image.LANCZOS),(0,0),ov.resize((S,S),Image.LANCZOS))
        d=ImageDraw.Draw(im)
        # crosses / stars
        for x,y,rr in [(980,290,24),(1070,520,13),(900,430,10),(1150,250,8),(980,720,7)]:
            d.line([x-rr,y,x+rr,y],fill=c3,width=4); d.line([x,y-rr,x,y+rr],fill=c3,width=4)
        # gold diagonal strip
        d.polygon([(0,800),(S,640),(S,704),(0,864)],fill=GOLD)
        d.rectangle([0,930,S,S],fill=INK)
        text((60,978),"夜航手册",font(cn,112),c3)
        text((S-60,992),"NIGHT ORBIT MANUAL",font(bhn,42),OLDGOLD,anchor="ra")
        text((S-64,1050),album["cover_no"],font(mono,36),c3,anchor="ra")
        text((718,410),"夜航",font(cn,46),c3,anchor="ma")
    elif key=="morning":
        # ochre sun sliced by horizon and teal bars
        d.ellipse([540,180,1240,880],fill=GOLD)
        for i in range(8):
            y=520+i*48; d.rectangle([480,y,S,y+22],fill=c1)
        d.rectangle([0,690,S,860],fill=PRUSSIAN)
        for i in range(7): d.line([0,730+i*18,S,625+i*22],fill=MIST,width=5)
        d.rectangle([0,150,360,640],fill=RED)
        d.polygon([(0,690),(360,640),(360,860),(0,860)],fill=WINE)
        text((44,184),"晨光",font(cn,144),CREAM)
        text((44,360),"切片",font(cn,144),CREAM)
        text((44,568),"06:07",font(mono,64),OLDGOLD)
        d.rectangle([0,910,S,S],fill=c3)
        text((58,934),album["cover_latin"],font(imp,104),INK)
        text((60,1080),"顾北  /  GU BEI",font(cn,48),INK)
        text((S-60,1100),album["cover_no"],font(mono,42),INK,anchor="ra")
        # tiny wide rays
        for i in range(12): d.line([(1090+i*12,90),(1140+i*24,330)],fill=RED,width=8)
    elif key=="etude":
        d.rectangle([0,0,490,S],fill=NAVY)
        # piano-key-like vertical blocks
        for i in range(6):
            y=140+i*150
            d.rectangle([70,y,300+(i%3)*40,y+76],fill=CREAM if i%2==0 else MIST)
            d.rectangle([300+(i%3)*40,y,420+(i%3)*45,y+76],fill=INK)
        # large diagonal staff lines
        for i in range(8): d.line([(0,790+i*26),(S,190+i*52)],fill=CREAM if i%3 else MIST,width=5 if i%4 else 12)
        # arc orbit with small gold planet
        d.arc([540,310,1290,1020],180,350,fill=GOLD,width=10)
        d.ellipse([1090,382,1154,446],fill=GOLD)
        d.rectangle([0,0,S,92],fill=CREAM)
        text((42,18),"ÉTUDES POUR LE CIEL  /  VOL. 03",font(mono,38),INK)
        text((548,620),"钢青",font(cn,182),CREAM)
        text((548,832),"练习曲",font(cn,182),CREAM)
        text((556,1060),album["cover_latin"],font(bhn,54),INK)
        text((556,1140),"池砚 · 钢琴独奏",font(cn,44),CREAM)
        text((S-56,1056),album["cover_no"],font(mono,46),GOLD,anchor="ra")
    elif key=="gold":
        # concentric record / sun
        for r in range(390,80,-46): d.ellipse([640-r,500-r,640+r,500+r],fill=c1 if r%92==0 else (INK if (r//46)%2 else WINE))
        d.ellipse([540,400,740,600],fill=GOLD); d.ellipse([620,480,660,520],fill=INK)
        d.polygon([(0,0),(440,0),(0,530)],fill=INK)
        d.polygon([(S,170),(S,378),(810,280)],fill=RED)
        # rays
        for i in range(18):
            a=math.radians(i*20); x=640+math.cos(a)*430; y=500+math.sin(a)*430
            d.line([(640+math.cos(a)*380,500+math.sin(a)*380),(x,y)],fill=RED if i%2 else GOLD,width=12)
        d.rectangle([0,1010,S,S],fill=INK)
        text((54,1024),"旧金时代",font(cn,126),OLDGOLD)
        text((S-56,1046),"THE OLD GOLD HOURS",font(bhn,46),CREAM,anchor="ra")
        text((S-56,1108),"南方电报局  ·  "+album["cover_no"],font(cn,38),GOLD,anchor="ra")
        d.polygon([(0,0),(680,0),(0,220)],fill=INK)
        text((54,34),"SIDE A",font(imp,126),OLDGOLD)
        text((56,166),"33 1/3 RPM",font(mono,46),CREAM)
    elif key=="salt":
        # constellation + salt horizon blocks
        pts=[(150,330),(360,190),(610,410),(820,230),(1040,390),(1140,690),(860,840),(650,610),(420,810),(210,620)]
        for i in range(len(pts)):
            d.line([pts[i],pts[(i+1)%len(pts)]],fill=INK,width=5)
        for i,(x,y) in enumerate(pts):
            r=22 if i%3==0 else 13
            d.ellipse([x-r,y-r,x+r,y+r],fill=RED if i%3==0 else c1,outline=INK,width=5)
        # big olive block + red star shape
        d.rectangle([0,930,460,S],fill=OLIVE)
        d.polygon([(780,930),(880,680),(980,930)],fill=RED)
        d.rectangle([S-300,880,260,40],fill=INK) if False else None
        d.rectangle([S-270,730,S-80,930],fill=GOLD)
        d.rectangle([S-270,930,S,970],fill=INK)
        text((52,962),"盐与星图",font(cn,150),CREAM)
        text((S-54,982),"SALT & STAR CHARTS",font(bhn,48),INK,anchor="ra")
        text((S-54,1044),"引力诗社  /  "+album["cover_no"],font(cn,38),INK,anchor="ra")
        text((56,54),"FIELD NOTES 05",font(mono,42),INK)
        text((56,108),"北纬 36° · 夜观星象",font(cn,36),INK)
    else:
        # low orbit signals: hard red circle, arcs, grid
        d.rectangle([0,0,S,90],fill=RED); text((46,17),"MONO LIGHTHOUSE  /  FREQ 437.8",font(mono,38),CREAM)
        for i in range(9): d.line([(0,170+i*128),(S,170+i*128)],fill=STEEL,width=2)
        for i in range(10): d.line([(90+i*128,0),(90+i*128,S)],fill=STEEL,width=2)
        d.ellipse([520,300,1120,900],fill=RED)
        for i,r in enumerate([120,210,300,390]): d.arc([820-r,640-r,820+r,640+r],200,340,fill=CREAM,width=14 if i%2==0 else 8)
        d.rectangle([0,615,620,705],fill=CREAM)
        d.rectangle([0,740,400,790],fill=GOLD)
        d.rectangle([0,960,S,S],fill=RED)
        text((56,978),"低轨信号",font(cn,142),CREAM)
        text((S-54,1008),"LOW ORBIT",font(imp,70),CREAM,anchor="ra")
        text((S-54,1080),"SIGNALS  /  "+album["cover_no"],font(mono,38),CREAM,anchor="ra")
        text((60,365),"低轨",font(cn,138),CREAM)
        text((60,520),"SIGNAL",font(imp,150),OLDGOLD)
        # small satellite dots
        for x,y in [(1150,180),(1200,240),(1080,130)]: d.ellipse([x-10,y-10,x+10,y+10],fill=GOLD)
    # subtle print grain
    arr=np.array(im).astype(np.int16)
    grng=np.random.default_rng(int(album["year"]))
    noise=grng.normal(0,2.2,(S,S,1)).astype(np.int16)
    arr=np.clip(arr+noise,0,255).astype(np.uint8)
    Image.fromarray(arr).resize((640,640),Image.LANCZOS).save(out,"JPEG",quality=91,optimize=True)


def write_lrc(path: Path, key: str, dur: float):
    pairs=LYRICS[key]; n=len(pairs)
    # Start near 1.2s, leave room for gradual lines
    span=max(dur-14, n*2.6); step=span/n
    out=[]
    for i,(orig,trans) in enumerate(pairs):
        t=1.4 + i*step
        mm=int(t//60); ss=t-mm*60
        stamp=f"[{mm:02d}:{ss:05.2f}]"
        out.append(stamp+orig)
        if key in ("telegraph","sea","lullaby","orbit","echo"):
            out.append(stamp+trans)
        if i==n-1:
            out.append(stamp+" ")
    path.write_text("\n".join(out)+"\n",encoding="utf-8")


def main():
    ap=argparse.ArgumentParser(); ap.add_argument("--out",default=str(ROOT/".tmp"/"round4"/"music")); ap.add_argument("--covers-only",action="store_true"); ap.add_argument("--audio-only",action="store_true")
    args=ap.parse_args(); out=Path(args.out); out.mkdir(parents=True,exist_ok=True); tmp=ROOT/".tmp"/"round4"/"synth"; tmp.mkdir(parents=True,exist_ok=True)
    if not args.audio_only:
        for a in ALBUMS:
            cp=tmp/f"cover_{a['key']}.jpg"; draw_cover(a,cp); (out/"artwork").mkdir(exist_ok=True); (out/"artwork"/f"{a['key']}.jpg").write_bytes(cp.read_bytes()); print("cover",a["key"],cp.stat().st_size,flush=True)
        if args.covers_only: return
    if not Path(FFMPEG).exists(): raise SystemExit("ffmpeg not found: "+FFMPEG)
    for ai,a in enumerate(ALBUMS):
        folder=out/f"{ai+1:02d} {a['artist']} - {a['title']}"; folder.mkdir(parents=True,exist_ok=True); cp=tmp/f"cover_{a['key']}.jpg"
        if not cp.exists(): draw_cover(a,cp)
        for ti,t in enumerate(a["tracks"]):
            title=t["title"]; wav=tmp/f"{a['key']}_{ti+1}.wav"; mp3=folder/f"{ti+1:02d} {title}.mp3"
            if not mp3.exists():
                print("synth",title,flush=True); write_wav(wav,synth_track(t,t["style"]))
                cmd=[FFMPEG,"-hide_banner","-loglevel","error","-y","-i",str(wav),"-i",str(cp),"-map","0:a","-map","1:v","-c:a","libmp3lame","-b:a","192k","-ar","44100","-ac","2","-c:v","copy","-id3v2_version","3","-metadata",f"title={title}","-metadata",f"artist={a['artist']}","-metadata",f"album={a['title']}","-metadata",f"album_artist={a['artist']}","-metadata",f"genre={a['genre']}","-metadata",f"date={a['year']}","-metadata",f"track={ti+1}/{len(a['tracks'])}","-metadata:s:v","title=Album cover","-metadata:s:v","comment=Cover (front)",str(mp3)]
                subprocess.run(cmd,check=True); wav.unlink(missing_ok=True)
            if t.get("lrc"): write_lrc(folder/f"{ti+1:02d} {title}.lrc",t["lrc"],t["dur"])
            print("track",mp3.name,mp3.stat().st_size,flush=True)
    print("DONE",out)

if __name__=="__main__": main()
