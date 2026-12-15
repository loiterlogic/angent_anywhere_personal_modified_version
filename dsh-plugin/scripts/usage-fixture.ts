/** Real wire shapes captured from GET /api/v2/usage/report and /usage/settings,
 * trimmed to a readable size. Amounts stay decimal strings exactly as the
 * Server sends them. */

export const USAGE_REPORT = {
  "timeZone": "Asia/Shanghai",
  "fromDate": "2026-12-04",
  "toDate": "2026-12-10",
  "totals": {
    "inputTokens": 1347411553,
    "outputTokens": 16218188,
    "cacheReadTokens": 1685092720,
    "cacheWriteTokens": 0,
    "reasoningTokens": 388169,
    "replies": 3339,
    "calls": 20311,
    "toolCalls": 26722,
    "fileReads": 2636,
    "fileEdits": 2046,
    "shellCommands": 18105,
    "tokens": 3048722461,
    "costCny": "3677.193445120872"
  },
  "averageCostCny": "0.181044431349",
  "cacheHitRate": 0.9690104490456547,
  "days": [
    {
      "inputTokens": 231912872,
      "outputTokens": 2085377,
      "cacheReadTokens": 142304316,
      "cacheWriteTokens": null,
      "reasoningTokens": 125582,
      "replies": 606,
      "calls": 2544,
      "toolCalls": 3435,
      "fileReads": 290,
      "fileEdits": 282,
      "shellCommands": 2442,
      "tokens": 376302565,
      "costCny": "478.633593428535",
      "date": "2026-12-04"
    },
    {
      "inputTokens": 297753100,
      "outputTokens": 3497034,
      "cacheReadTokens": 197601173,
      "cacheWriteTokens": 0,
      "reasoningTokens": 114,
      "replies": 389,
      "calls": 3998,
      "toolCalls": 6299,
      "fileReads": 889,
      "fileEdits": 726,
      "shellCommands": 3655,
      "tokens": 498851307,
      "costCny": "637.03138436946",
      "date": "2026-12-05"
    },
    {
      "inputTokens": 108840637,
      "outputTokens": 2712358,
      "cacheReadTokens": 510245353,
      "cacheWriteTokens": 0,
      "reasoningTokens": 91993,
      "replies": 666,
      "calls": 3560,
      "toolCalls": 4020,
      "fileReads": 365,
      "fileEdits": 270,
      "shellCommands": 2869,
      "tokens": 621798348,
      "costCny": "424.128668128799",
      "date": "2026-12-06"
    },
    {
      "inputTokens": 124825916,
      "outputTokens": 2986198,
      "cacheReadTokens": 334985354,
      "cacheWriteTokens": 0,
      "reasoningTokens": 169236,
      "replies": 323,
      "calls": 3468,
      "toolCalls": 3445,
      "fileReads": 290,
      "fileEdits": 242,
      "shellCommands": 2170,
      "tokens": 462797468,
      "costCny": "539.096863932748",
      "date": "2026-12-07"
    },
    {
      "inputTokens": 209882031,
      "outputTokens": 2678796,
      "cacheReadTokens": 300916437,
      "cacheWriteTokens": 0,
      "reasoningTokens": 1244,
      "replies": 714,
      "calls": 3540,
      "toolCalls": 4605,
      "fileReads": 351,
      "fileEdits": 225,
      "shellCommands": 3612,
      "tokens": 513477264,
      "costCny": "602.108008862333",
      "date": "2026-12-08"
    },
    {
      "inputTokens": 97892669,
      "outputTokens": 1056189,
      "cacheReadTokens": 137089943,
      "cacheWriteTokens": null,
      "reasoningTokens": null,
      "replies": 265,
      "calls": 1646,
      "toolCalls": 2235,
      "fileReads": 57,
      "fileEdits": 91,
      "shellCommands": 1925,
      "tokens": 236038801,
      "costCny": "200.676226353477",
      "date": "2026-12-09"
    },
    {
      "inputTokens": 276304328,
      "outputTokens": 1202236,
      "cacheReadTokens": 61950144,
      "cacheWriteTokens": null,
      "reasoningTokens": null,
      "replies": 376,
      "calls": 1555,
      "toolCalls": 2683,
      "fileReads": 394,
      "fileEdits": 210,
      "shellCommands": 1432,
      "tokens": 339456708,
      "costCny": "795.51870004552",
      "date": "2026-12-10"
    }
  ],
  "hours": [
    {
      "inputTokens": 840004,
      "outputTokens": 4802,
      "cacheReadTokens": null,
      "cacheWriteTokens": null,
      "reasoningTokens": null,
      "replies": 3,
      "calls": 14,
      "toolCalls": 15,
      "fileReads": 0,
      "fileEdits": 0,
      "shellCommands": 12,
      "tokens": 844806,
      "costCny": "0.859212",
      "weekday": 0,
      "hour": 7
    },
    {
      "inputTokens": 2964083,
      "outputTokens": 32401,
      "cacheReadTokens": 352512,
      "cacheWriteTokens": 0,
      "reasoningTokens": 1143,
      "replies": 9,
      "calls": 49,
      "toolCalls": 44,
      "fileReads": 2,
      "fileEdits": 1,
      "shellCommands": 36,
      "tokens": 3348996,
      "costCny": "4.13296714216",
      "weekday": 0,
      "hour": 8
    },
    {
      "inputTokens": 5214418,
      "outputTokens": 72323,
      "cacheReadTokens": 7339776,
      "cacheWriteTokens": 0,
      "reasoningTokens": 7326,
      "replies": 11,
      "calls": 145,
      "toolCalls": 114,
      "fileReads": 0,
      "fileEdits": 3,
      "shellCommands": 104,
      "tokens": 12626517,
      "costCny": "19.20096704968",
      "weekday": 0,
      "hour": 9
    },
    {
      "inputTokens": 13728632,
      "outputTokens": 173706,
      "cacheReadTokens": 7018752,
      "cacheWriteTokens": 0,
      "reasoningTokens": 3929,
      "replies": 18,
      "calls": 174,
      "toolCalls": 169,
      "fileReads": 9,
      "fileEdits": 6,
      "shellCommands": 146,
      "tokens": 20921090,
      "costCny": "37.17477813136",
      "weekday": 0,
      "hour": 10
    },
    {
      "inputTokens": 309519,
      "outputTokens": 24002,
      "cacheReadTokens": 15150080,
      "cacheWriteTokens": 0,
      "reasoningTokens": 7263,
      "replies": null,
      "calls": 53,
      "toolCalls": null,
      "fileReads": null,
      "fileEdits": null,
      "shellCommands": null,
      "tokens": 15483601,
      "costCny": "15.8719369463",
      "weekday": 0,
      "hour": 11
    },
    {
      "inputTokens": 38537565,
      "outputTokens": 128423,
      "cacheReadTokens": 12075520,
      "cacheWriteTokens": 0,
      "reasoningTokens": 8994,
      "replies": 51,
      "calls": 182,
      "toolCalls": 162,
      "fileReads": 0,
      "fileEdits": 8,
      "shellCommands": 138,
      "tokens": 50741508,
      "costCny": "48.29160923466",
      "weekday": 0,
      "hour": 12
    }
  ],
  "rankings": {
    "models": [
      {
        "inputTokens": 1282181311,
        "outputTokens": 8109285,
        "cacheReadTokens": 211830988,
        "cacheWriteTokens": null,
        "reasoningTokens": null,
        "replies": 2086,
        "calls": 11050,
        "toolCalls": 13619,
        "fileReads": 263,
        "fileEdits": 460,
        "shellCommands": 11527,
        "tokens": 1502121584,
        "costCny": "1739.6685028",
        "key": "deepseek-v4.1-flash",
        "color": 0
      },
      {
        "inputTokens": 11729769,
        "outputTokens": 2773142,
        "cacheReadTokens": 402785742,
        "cacheWriteTokens": null,
        "reasoningTokens": null,
        "replies": 196,
        "calls": 1835,
        "toolCalls": 3733,
        "fileReads": 1024,
        "fileEdits": 645,
        "shellCommands": 1309,
        "tokens": 417288653,
        "costCny": "917.286397892436",
        "key": "gemini-4-neon-high",
        "color": 1
      },
      {
        "inputTokens": 31962482,
        "outputTokens": 1850916,
        "cacheReadTokens": 403059685,
        "cacheWriteTokens": 0,
        "reasoningTokens": 261884,
        "replies": 241,
        "calls": 2654,
        "toolCalls": 3121,
        "fileReads": 906,
        "fileEdits": 484,
        "shellCommands": 547,
        "tokens": 436873083,
        "costCny": "820.585025413375",
        "key": "gpt-6.2-sol",
        "color": 2
      },
      {
        "inputTokens": 914396,
        "outputTokens": 255330,
        "cacheReadTokens": 10938659,
        "cacheWriteTokens": null,
        "reasoningTokens": null,
        "replies": 12,
        "calls": 72,
        "toolCalls": 175,
        "fileReads": 51,
        "fileEdits": 49,
        "shellCommands": 49,
        "tokens": 12108385,
        "costCny": "54.914690976847",
        "key": "gemini-4-neon-xhigh",
        "color": 3
      },
      {
        "inputTokens": 17218544,
        "outputTokens": 2599413,
        "cacheReadTokens": 525109120,
        "cacheWriteTokens": null,
        "reasoningTokens": null,
        "replies": 439,
        "calls": 3941,
        "toolCalls": 5007,
        "fileReads": 193,
        "fileEdits": 236,
        "shellCommands": 4093,
        "tokens": 544927077,
        "costCny": "54.26961708",
        "key": "deepseek-v4.1-flash-1017",
        "color": 4
      },
      {
        "inputTokens": 1802053,
        "outputTokens": 301143,
        "cacheReadTokens": 113241840,
        "cacheWriteTokens": null,
        "reasoningTokens": null,
        "replies": 256,
        "calls": 448,
        "toolCalls": 704,
        "fileReads": 157,
        "fileEdits": 141,
        "shellCommands": 332,
        "tokens": 115345036,
        "costCny": "53.733678548155",
        "key": "minimax-m4",
        "color": null
      },
      {
        "inputTokens": 448800,
        "outputTokens": 108553,
        "cacheReadTokens": 1800580,
        "cacheWriteTokens": null,
        "reasoningTokens": null,
        "replies": 4,
        "calls": 37,
        "toolCalls": 48,
        "fileReads": 17,
        "fileEdits": 13,
        "shellCommands": 17,
        "tokens": 2357933,
        "costCny": "28.9242030668",
        "key": "claude-opus-5-5-high",
        "color": null
      },
      {
        "inputTokens": 295253,
        "outputTokens": 188279,
        "cacheReadTokens": 14017148,
        "cacheWriteTokens": null,
        "reasoningTokens": 125582,
        "replies": 70,
        "calls": 150,
        "toolCalls": 209,
        "fileReads": 18,
        "fileEdits": 16,
        "shellCommands": 152,
        "tokens": 14500680,
        "costCny": "2.457020305703",
        "key": "MiniMax-M3.1-Flash",
        "color": null
      }
    ],
    "tools": [
      {
        "inputTokens": 1326618433,
        "outputTokens": 12277827,
        "cacheReadTokens": 961319325,
        "cacheWriteTokens": null,
        "reasoningTokens": 126207,
        "replies": 3114,
        "calls": 16786,
        "toolCalls": 22740,
        "fileReads": 1540,
        "fileEdits": 1339,
        "shellCommands": 16715,
        "tokens": 2300215585,
        "costCny": "2315.640908378373",
        "key": "dsh",
        "color": 0
      },
      {
        "inputTokens": 13351242,
        "outputTokens": 3152676,
        "cacheReadTokens": 416149459,
        "cacheWriteTokens": null,
        "reasoningTokens": null,
        "replies": 225,
        "calls": 1977,
        "toolCalls": 3982,
        "fileReads": 1096,
        "fileEdits": 707,
        "shellCommands": 1390,
        "tokens": 432653377,
        "costCny": "1004.620016446625",
        "key": "antigravity",
        "color": 1
      },
      {
        "inputTokens": 7441878,
        "outputTokens": 787685,
        "cacheReadTokens": 307623936,
        "cacheWriteTokens": 0,
        "reasoningTokens": 261962,
        "replies": null,
        "calls": 1548,
        "toolCalls": null,
        "fileReads": null,
        "fileEdits": null,
        "shellCommands": null,
        "tokens": 315853499,
        "costCny": "356.932520295874",
        "key": "codex",
        "color": 2
      }
    ],
    "projects": [
      {
        "inputTokens": 178986109,
        "outputTokens": 6701041,
        "cacheReadTokens": 871590715,
        "cacheWriteTokens": 0,
        "reasoningTokens": 387466,
        "replies": 1061,
        "calls": 8288,
        "toolCalls": 9532,
        "fileReads": 989,
        "fileEdits": 730,
        "shellCommands": 6673,
        "tokens": 1057277865,
        "costCny": "1359.269471413881",
        "key": "/home/chen/AGC",
        "color": 0
      },
      {
        "inputTokens": 596738105,
        "outputTokens": 3200891,
        "cacheReadTokens": 299491068,
        "cacheWriteTokens": null,
        "reasoningTokens": null,
        "replies": 1052,
        "calls": 4630,
        "toolCalls": 6751,
        "fileReads": 519,
        "fileEdits": 356,
        "shellCommands": 5042,
        "tokens": 899430064,
        "costCny": "1265.832218087858",
        "key": "/mnt/shared/20_Study/project/agentanywhere",
        "color": 1
      },
      {
        "inputTokens": 227954489,
        "outputTokens": 2271074,
        "cacheReadTokens": 233675492,
        "cacheWriteTokens": null,
        "reasoningTokens": null,
        "replies": 424,
        "calls": 2754,
        "toolCalls": 4362,
        "fileReads": 650,
        "fileEdits": 516,
        "shellCommands": 2519,
        "tokens": 463901055,
        "costCny": "364.872794609527",
        "key": "/home/chen/文档/deepseek-harness/dsh-float-chat",
        "color": 2
      },
      {
        "inputTokens": 232959244,
        "outputTokens": 1278678,
        "cacheReadTokens": 27049324,
        "cacheWriteTokens": null,
        "reasoningTokens": null,
        "replies": 306,
        "calls": 1991,
        "toolCalls": 2517,
        "fileReads": 36,
        "fileEdits": 52,
        "shellCommands": 2153,
        "tokens": 261287246,
        "costCny": "268.501455986433",
        "key": "/home/chen/文档/deepseek-harness/default-workspace",
        "color": 3
      },
      {
        "inputTokens": 38697992,
        "outputTokens": 1267061,
        "cacheReadTokens": 69351105,
        "cacheWriteTokens": null,
        "reasoningTokens": null,
        "replies": 102,
        "calls": 1208,
        "toolCalls": 1727,
        "fileReads": 233,
        "fileEdits": 170,
        "shellCommands": 686,
        "tokens": 109316158,
        "costCny": "154.612271468435",
        "key": "/mnt/shared/20_Study/考研/学习系统",
        "color": 4
      },
      {
        "inputTokens": 52039167,
        "outputTokens": 122772,
        "cacheReadTokens": null,
        "cacheWriteTokens": null,
        "reasoningTokens": null,
        "replies": 62,
        "calls": 156,
        "toolCalls": 151,
        "fileReads": 0,
        "fileEdits": 8,
        "shellCommands": 126,
        "tokens": 52161939,
        "costCny": "52.530255",
        "key": "/mnt/shared/20_Study/考研/数一/高等数学",
        "color": null
      },
      {
        "inputTokens": 413401,
        "outputTokens": 102400,
        "cacheReadTokens": 278646,
        "cacheWriteTokens": null,
        "reasoningTokens": null,
        "replies": 32,
        "calls": 54,
        "toolCalls": 39,
        "fileReads": 0,
        "fileEdits": 13,
        "shellCommands": 4,
        "tokens": 794447,
        "costCny": "12.55991948763",
        "key": "/home/chen/文档/temp",
        "color": null
      },
      {
        "inputTokens": 10129089,
        "outputTokens": 284385,
        "cacheReadTokens": 25792768,
        "cacheWriteTokens": null,
        "reasoningTokens": null,
        "replies": 22,
        "calls": 208,
        "toolCalls": 274,
        "fileReads": 15,
        "fileEdits": 45,
        "shellCommands": 202,
        "tokens": 36206242,
        "costCny": "11.78248436",
        "key": "/mnt/shared/20_Study/project/Folio-v2",
        "color": null
      }
    ],
  },
  "largestSessions": [
    {
      "inputTokens": 245356181,
      "outputTokens": 641662,
      "cacheReadTokens": 31949682,
      "cacheWriteTokens": null,
      "reasoningTokens": null,
      "replies": 227,
      "calls": 980,
      "toolCalls": 1679,
      "fileReads": 200,
      "fileEdits": 96,
      "shellCommands": 1018,
      "tokens": 277947525,
      "costCny": "633.62556237757",
      "tool": "dsh",
      "sessionId": "aa_c60b316d9653fce8_sess_BUdQA5KfwXBXWg",
      "project": "/mnt/shared/20_Study/project/agentanywhere"
    },
    {
      "inputTokens": 5322059,
      "outputTokens": 490630,
      "cacheReadTokens": 199033216,
      "cacheWriteTokens": 0,
      "reasoningTokens": 168376,
      "replies": null,
      "calls": 907,
      "toolCalls": null,
      "fileReads": null,
      "fileEdits": null,
      "shellCommands": null,
      "tokens": 204845905,
      "costCny": "237.02774878278",
      "tool": "codex",
      "sessionId": "01a24ddf-853d-7740-9c63-214780d578d8",
      "project": "/home/chen/AGC"
    },
    {
      "inputTokens": 2368115,
      "outputTokens": 539688,
      "cacheReadTokens": 110508952,
      "cacheWriteTokens": null,
      "reasoningTokens": null,
      "replies": 42,
      "calls": 378,
      "toolCalls": 693,
      "fileReads": 189,
      "fileEdits": 94,
      "shellCommands": 284,
      "tokens": 113416755,
      "costCny": "212.440144201766",
      "tool": "antigravity",
      "sessionId": "9c0ca80a-f7ec-47e1-928c-8024a9302c11",
      "project": "/home/chen/AGC"
    }
  ],
  "options": {
    "tools": [
      {
        "key": "antigravity",
        "deleted": false
      },
      {
        "key": "codex",
        "deleted": false
      },
      {
        "key": "dsh",
        "deleted": false
      }
    ],
    "models": [
      {
        "key": "DeepSeek-V4-Flash-Official",
        "deleted": false
      },
      {
        "key": "MiniMax-M3.1-Flash",
        "deleted": false
      },
      {
        "key": "claude-opus-5-5-high",
        "deleted": false
      },
      {
        "key": "claude-opus-5-5-medium",
        "deleted": false
      },
      {
        "key": "claude-opus-5.5",
        "deleted": false
      },
      {
        "key": "deepseek-v4.1-flash",
        "deleted": false
      }
    ],
    "projects": [
      {
        "key": "/home/chen/.dsh/profiles/desktop",
        "deleted": false
      },
      {
        "key": "/home/chen/AGC",
        "deleted": false
      },
      {
        "key": "/home/chen/AGC-paper-baseline",
        "deleted": false
      },
      {
        "key": "/home/chen/AGC-paper-step2",
        "deleted": false
      }
    ],
    "channels": [
      {
        "key": "apigoto",
        "deleted": false
      },
      {
        "key": "codearts",
        "deleted": false
      },
      {
        "key": "cow",
        "deleted": false
      }
    ],
    "groups": [],
  },
  "peak": [
    {
      "model": "DeepSeek-V4-Flash-Official",
      "period": "base",
      "nextAt": null,
      "nextPeriod": null
    },
    {
      "model": "MiniMax-M3.1-Flash",
      "period": "base",
      "nextAt": null,
      "nextPeriod": null
    }
  ],
  "dayHours": [
    {
      "inputTokens": 231912872,
      "outputTokens": 2085377,
      "cacheReadTokens": 142304316,
      "cacheWriteTokens": null,
      "reasoningTokens": 125582,
      "replies": 606,
      "calls": 2544,
      "toolCalls": 3435,
      "fileReads": 290,
      "fileEdits": 282,
      "shellCommands": 2442,
      "tokens": 18815128,
      "costCny": "23.931679671427",
      "date": "2026-12-04",
      "hour": 0
    },
    {
      "inputTokens": 231912872,
      "outputTokens": 2085377,
      "cacheReadTokens": 142304316,
      "cacheWriteTokens": null,
      "reasoningTokens": 125582,
      "replies": 606,
      "calls": 2544,
      "toolCalls": 3435,
      "fileReads": 290,
      "fileEdits": 282,
      "shellCommands": 2442,
      "tokens": 7526051,
      "costCny": "9.572671868571",
      "date": "2026-12-04",
      "hour": 1
    },
    {
      "inputTokens": 231912872,
      "outputTokens": 2085377,
      "cacheReadTokens": 142304316,
      "cacheWriteTokens": null,
      "reasoningTokens": 125582,
      "replies": 606,
      "calls": 2544,
      "toolCalls": 3435,
      "fileReads": 290,
      "fileEdits": 282,
      "shellCommands": 2442,
      "tokens": 11289076,
      "costCny": "14.359007802856",
      "date": "2026-12-04",
      "hour": 2
    },
    {
      "inputTokens": 231912872,
      "outputTokens": 2085377,
      "cacheReadTokens": 142304316,
      "cacheWriteTokens": null,
      "reasoningTokens": 125582,
      "replies": 606,
      "calls": 2544,
      "toolCalls": 3435,
      "fileReads": 290,
      "fileEdits": 282,
      "shellCommands": 2442,
      "tokens": 22578153,
      "costCny": "28.718015605712",
      "date": "2026-12-04",
      "hour": 3
    },
    {
      "inputTokens": 231912872,
      "outputTokens": 2085377,
      "cacheReadTokens": 142304316,
      "cacheWriteTokens": null,
      "reasoningTokens": 125582,
      "replies": 606,
      "calls": 2544,
      "toolCalls": 3435,
      "fileReads": 290,
      "fileEdits": 282,
      "shellCommands": 2442,
      "tokens": 37630256,
      "costCny": "47.863359342853",
      "date": "2026-12-04",
      "hour": 4
    },
    {
      "inputTokens": 231912872,
      "outputTokens": 2085377,
      "cacheReadTokens": 142304316,
      "cacheWriteTokens": null,
      "reasoningTokens": 125582,
      "replies": 606,
      "calls": 2544,
      "toolCalls": 3435,
      "fileReads": 290,
      "fileEdits": 282,
      "shellCommands": 2442,
      "tokens": 52682359,
      "costCny": "67.008703079995",
      "date": "2026-12-04",
      "hour": 5
    },
    {
      "inputTokens": 231912872,
      "outputTokens": 2085377,
      "cacheReadTokens": 142304316,
      "cacheWriteTokens": null,
      "reasoningTokens": 125582,
      "replies": 606,
      "calls": 2544,
      "toolCalls": 3435,
      "fileReads": 290,
      "fileEdits": 282,
      "shellCommands": 2442,
      "tokens": 45156307,
      "costCny": "57.436031211424",
      "date": "2026-12-04",
      "hour": 6
    },
    {
      "inputTokens": 231912872,
      "outputTokens": 2085377,
      "cacheReadTokens": 142304316,
      "cacheWriteTokens": null,
      "reasoningTokens": 125582,
      "replies": 606,
      "calls": 2544,
      "toolCalls": 3435,
      "fileReads": 290,
      "fileEdits": 282,
      "shellCommands": 2442,
      "tokens": 37630256,
      "costCny": "47.863359342853",
      "date": "2026-12-04",
      "hour": 7
    },
    {
      "inputTokens": 231912872,
      "outputTokens": 2085377,
      "cacheReadTokens": 142304316,
      "cacheWriteTokens": null,
      "reasoningTokens": 125582,
      "replies": 606,
      "calls": 2544,
      "toolCalls": 3435,
      "fileReads": 290,
      "fileEdits": 282,
      "shellCommands": 2442,
      "tokens": 33867230,
      "costCny": "43.077023408568",
      "date": "2026-12-04",
      "hour": 8
    },
    {
      "inputTokens": 231912872,
      "outputTokens": 2085377,
      "cacheReadTokens": 142304316,
      "cacheWriteTokens": null,
      "reasoningTokens": 125582,
      "replies": 606,
      "calls": 2544,
      "toolCalls": 3435,
      "fileReads": 290,
      "fileEdits": 282,
      "shellCommands": 2442,
      "tokens": 30104205,
      "costCny": "38.290687474283",
      "date": "2026-12-04",
      "hour": 9
    },
    {
      "inputTokens": 231912872,
      "outputTokens": 2085377,
      "cacheReadTokens": 142304316,
      "cacheWriteTokens": null,
      "reasoningTokens": 125582,
      "replies": 606,
      "calls": 2544,
      "toolCalls": 3435,
      "fileReads": 290,
      "fileEdits": 282,
      "shellCommands": 2442,
      "tokens": 26341179,
      "costCny": "33.504351539997",
      "date": "2026-12-04",
      "hour": 10
    },
    {
      "inputTokens": 231912872,
      "outputTokens": 2085377,
      "cacheReadTokens": 142304316,
      "cacheWriteTokens": null,
      "reasoningTokens": 125582,
      "replies": 606,
      "calls": 2544,
      "toolCalls": 3435,
      "fileReads": 290,
      "fileEdits": 282,
      "shellCommands": 2442,
      "tokens": 22578153,
      "costCny": "28.718015605712",
      "date": "2026-12-04",
      "hour": 11
    },
    {
      "inputTokens": 231912872,
      "outputTokens": 2085377,
      "cacheReadTokens": 142304316,
      "cacheWriteTokens": null,
      "reasoningTokens": 125582,
      "replies": 606,
      "calls": 2544,
      "toolCalls": 3435,
      "fileReads": 290,
      "fileEdits": 282,
      "shellCommands": 2442,
      "tokens": 15052102,
      "costCny": "19.145343737141",
      "date": "2026-12-04",
      "hour": 12
    },
    {
      "inputTokens": 231912872,
      "outputTokens": 2085377,
      "cacheReadTokens": 142304316,
      "cacheWriteTokens": null,
      "reasoningTokens": 125582,
      "replies": 606,
      "calls": 2544,
      "toolCalls": 3435,
      "fileReads": 290,
      "fileEdits": 282,
      "shellCommands": 2442,
      "tokens": 11289076,
      "costCny": "14.359007802856",
      "date": "2026-12-04",
      "hour": 13
    },
    {
      "inputTokens": 231912872,
      "outputTokens": 2085377,
      "cacheReadTokens": 142304316,
      "cacheWriteTokens": null,
      "reasoningTokens": 125582,
      "replies": 606,
      "calls": 2544,
      "toolCalls": 3435,
      "fileReads": 290,
      "fileEdits": 282,
      "shellCommands": 2442,
      "tokens": 3763025,
      "costCny": "4.786335934285",
      "date": "2026-12-04",
      "hour": 14
    },
    {
      "inputTokens": 297753100,
      "outputTokens": 3497034,
      "cacheReadTokens": 197601173,
      "cacheWriteTokens": 0,
      "reasoningTokens": 114,
      "replies": 389,
      "calls": 3998,
      "toolCalls": 6299,
      "fileReads": 889,
      "fileEdits": 726,
      "shellCommands": 3655,
      "tokens": 24942565,
      "costCny": "31.851569218473",
      "date": "2026-12-05",
      "hour": 0
    },
    {
      "inputTokens": 297753100,
      "outputTokens": 3497034,
      "cacheReadTokens": 197601173,
      "cacheWriteTokens": 0,
      "reasoningTokens": 114,
      "replies": 389,
      "calls": 3998,
      "toolCalls": 6299,
      "fileReads": 889,
      "fileEdits": 726,
      "shellCommands": 3655,
      "tokens": 9977026,
      "costCny": "12.740627687389",
      "date": "2026-12-05",
      "hour": 1
    },
    {
      "inputTokens": 297753100,
      "outputTokens": 3497034,
      "cacheReadTokens": 197601173,
      "cacheWriteTokens": 0,
      "reasoningTokens": 114,
      "replies": 389,
      "calls": 3998,
      "toolCalls": 6299,
      "fileReads": 889,
      "fileEdits": 726,
      "shellCommands": 3655,
      "tokens": 14965539,
      "costCny": "19.110941531084",
      "date": "2026-12-05",
      "hour": 2
    },
    {
      "inputTokens": 297753100,
      "outputTokens": 3497034,
      "cacheReadTokens": 197601173,
      "cacheWriteTokens": 0,
      "reasoningTokens": 114,
      "replies": 389,
      "calls": 3998,
      "toolCalls": 6299,
      "fileReads": 889,
      "fileEdits": 726,
      "shellCommands": 3655,
      "tokens": 29931078,
      "costCny": "38.221883062168",
      "date": "2026-12-05",
      "hour": 3
    },
    {
      "inputTokens": 297753100,
      "outputTokens": 3497034,
      "cacheReadTokens": 197601173,
      "cacheWriteTokens": 0,
      "reasoningTokens": 114,
      "replies": 389,
      "calls": 3998,
      "toolCalls": 6299,
      "fileReads": 889,
      "fileEdits": 726,
      "shellCommands": 3655,
      "tokens": 49885130,
      "costCny": "63.703138436946",
      "date": "2026-12-05",
      "hour": 4
    },
    {
      "inputTokens": 297753100,
      "outputTokens": 3497034,
      "cacheReadTokens": 197601173,
      "cacheWriteTokens": 0,
      "reasoningTokens": 114,
      "replies": 389,
      "calls": 3998,
      "toolCalls": 6299,
      "fileReads": 889,
      "fileEdits": 726,
      "shellCommands": 3655,
      "tokens": 69839182,
      "costCny": "89.184393811724",
      "date": "2026-12-05",
      "hour": 5
    },
    {
      "inputTokens": 297753100,
      "outputTokens": 3497034,
      "cacheReadTokens": 197601173,
      "cacheWriteTokens": 0,
      "reasoningTokens": 114,
      "replies": 389,
      "calls": 3998,
      "toolCalls": 6299,
      "fileReads": 889,
      "fileEdits": 726,
      "shellCommands": 3655,
      "tokens": 59862156,
      "costCny": "76.443766124335",
      "date": "2026-12-05",
      "hour": 6
    },
    {
      "inputTokens": 297753100,
      "outputTokens": 3497034,
      "cacheReadTokens": 197601173,
      "cacheWriteTokens": 0,
      "reasoningTokens": 114,
      "replies": 389,
      "calls": 3998,
      "toolCalls": 6299,
      "fileReads": 889,
      "fileEdits": 726,
      "shellCommands": 3655,
      "tokens": 49885130,
      "costCny": "63.703138436946",
      "date": "2026-12-05",
      "hour": 7
    },
    {
      "inputTokens": 297753100,
      "outputTokens": 3497034,
      "cacheReadTokens": 197601173,
      "cacheWriteTokens": 0,
      "reasoningTokens": 114,
      "replies": 389,
      "calls": 3998,
      "toolCalls": 6299,
      "fileReads": 889,
      "fileEdits": 726,
      "shellCommands": 3655,
      "tokens": 44896617,
      "costCny": "57.332824593251",
      "date": "2026-12-05",
      "hour": 8
    },
    {
      "inputTokens": 297753100,
      "outputTokens": 3497034,
      "cacheReadTokens": 197601173,
      "cacheWriteTokens": 0,
      "reasoningTokens": 114,
      "replies": 389,
      "calls": 3998,
      "toolCalls": 6299,
      "fileReads": 889,
      "fileEdits": 726,
      "shellCommands": 3655,
      "tokens": 39908104,
      "costCny": "50.962510749557",
      "date": "2026-12-05",
      "hour": 9
    },
    {
      "inputTokens": 297753100,
      "outputTokens": 3497034,
      "cacheReadTokens": 197601173,
      "cacheWriteTokens": 0,
      "reasoningTokens": 114,
      "replies": 389,
      "calls": 3998,
      "toolCalls": 6299,
      "fileReads": 889,
      "fileEdits": 726,
      "shellCommands": 3655,
      "tokens": 34919591,
      "costCny": "44.592196905862",
      "date": "2026-12-05",
      "hour": 10
    },
    {
      "inputTokens": 297753100,
      "outputTokens": 3497034,
      "cacheReadTokens": 197601173,
      "cacheWriteTokens": 0,
      "reasoningTokens": 114,
      "replies": 389,
      "calls": 3998,
      "toolCalls": 6299,
      "fileReads": 889,
      "fileEdits": 726,
      "shellCommands": 3655,
      "tokens": 29931078,
      "costCny": "38.221883062168",
      "date": "2026-12-05",
      "hour": 11
    },
    {
      "inputTokens": 297753100,
      "outputTokens": 3497034,
      "cacheReadTokens": 197601173,
      "cacheWriteTokens": 0,
      "reasoningTokens": 114,
      "replies": 389,
      "calls": 3998,
      "toolCalls": 6299,
      "fileReads": 889,
      "fileEdits": 726,
      "shellCommands": 3655,
      "tokens": 19954052,
      "costCny": "25.481255374778",
      "date": "2026-12-05",
      "hour": 12
    },
    {
      "inputTokens": 297753100,
      "outputTokens": 3497034,
      "cacheReadTokens": 197601173,
      "cacheWriteTokens": 0,
      "reasoningTokens": 114,
      "replies": 389,
      "calls": 3998,
      "toolCalls": 6299,
      "fileReads": 889,
      "fileEdits": 726,
      "shellCommands": 3655,
      "tokens": 14965539,
      "costCny": "19.110941531084",
      "date": "2026-12-05",
      "hour": 13
    },
    {
      "inputTokens": 297753100,
      "outputTokens": 3497034,
      "cacheReadTokens": 197601173,
      "cacheWriteTokens": 0,
      "reasoningTokens": 114,
      "replies": 389,
      "calls": 3998,
      "toolCalls": 6299,
      "fileReads": 889,
      "fileEdits": 726,
      "shellCommands": 3655,
      "tokens": 4988513,
      "costCny": "6.370313843695",
      "date": "2026-12-05",
      "hour": 14
    },
    {
      "inputTokens": 108840637,
      "outputTokens": 2712358,
      "cacheReadTokens": 510245353,
      "cacheWriteTokens": 0,
      "reasoningTokens": 91993,
      "replies": 666,
      "calls": 3560,
      "toolCalls": 4020,
      "fileReads": 365,
      "fileEdits": 270,
      "shellCommands": 2869,
      "tokens": 31089917,
      "costCny": "21.20643340644",
      "date": "2026-12-06",
      "hour": 0
    },
    {
      "inputTokens": 108840637,
      "outputTokens": 2712358,
      "cacheReadTokens": 510245353,
      "cacheWriteTokens": 0,
      "reasoningTokens": 91993,
      "replies": 666,
      "calls": 3560,
      "toolCalls": 4020,
      "fileReads": 365,
      "fileEdits": 270,
      "shellCommands": 2869,
      "tokens": 12435966,
      "costCny": "8.482573362576",
      "date": "2026-12-06",
      "hour": 1
    },
    {
      "inputTokens": 108840637,
      "outputTokens": 2712358,
      "cacheReadTokens": 510245353,
      "cacheWriteTokens": 0,
      "reasoningTokens": 91993,
      "replies": 666,
      "calls": 3560,
      "toolCalls": 4020,
      "fileReads": 365,
      "fileEdits": 270,
      "shellCommands": 2869,
      "tokens": 18653950,
      "costCny": "12.723860043864",
      "date": "2026-12-06",
      "hour": 2
    },
    {
      "inputTokens": 108840637,
      "outputTokens": 2712358,
      "cacheReadTokens": 510245353,
      "cacheWriteTokens": 0,
      "reasoningTokens": 91993,
      "replies": 666,
      "calls": 3560,
      "toolCalls": 4020,
      "fileReads": 365,
      "fileEdits": 270,
      "shellCommands": 2869,
      "tokens": 37307900,
      "costCny": "25.447720087728",
      "date": "2026-12-06",
      "hour": 3
    },
    {
      "inputTokens": 108840637,
      "outputTokens": 2712358,
      "cacheReadTokens": 510245353,
      "cacheWriteTokens": 0,
      "reasoningTokens": 91993,
      "replies": 666,
      "calls": 3560,
      "toolCalls": 4020,
      "fileReads": 365,
      "fileEdits": 270,
      "shellCommands": 2869,
      "tokens": 62179834,
      "costCny": "42.41286681288",
      "date": "2026-12-06",
      "hour": 4
    },
    {
      "inputTokens": 108840637,
      "outputTokens": 2712358,
      "cacheReadTokens": 510245353,
      "cacheWriteTokens": 0,
      "reasoningTokens": 91993,
      "replies": 666,
      "calls": 3560,
      "toolCalls": 4020,
      "fileReads": 365,
      "fileEdits": 270,
      "shellCommands": 2869,
      "tokens": 87051768,
      "costCny": "59.378013538032",
      "date": "2026-12-06",
      "hour": 5
    },
    {
      "inputTokens": 108840637,
      "outputTokens": 2712358,
      "cacheReadTokens": 510245353,
      "cacheWriteTokens": 0,
      "reasoningTokens": 91993,
      "replies": 666,
      "calls": 3560,
      "toolCalls": 4020,
      "fileReads": 365,
      "fileEdits": 270,
      "shellCommands": 2869,
      "tokens": 74615801,
      "costCny": "50.895440175456",
      "date": "2026-12-06",
      "hour": 6
    },
    {
      "inputTokens": 108840637,
      "outputTokens": 2712358,
      "cacheReadTokens": 510245353,
      "cacheWriteTokens": 0,
      "reasoningTokens": 91993,
      "replies": 666,
      "calls": 3560,
      "toolCalls": 4020,
      "fileReads": 365,
      "fileEdits": 270,
      "shellCommands": 2869,
      "tokens": 62179834,
      "costCny": "42.41286681288",
      "date": "2026-12-06",
      "hour": 7
    },
    {
      "inputTokens": 108840637,
      "outputTokens": 2712358,
      "cacheReadTokens": 510245353,
      "cacheWriteTokens": 0,
      "reasoningTokens": 91993,
      "replies": 666,
      "calls": 3560,
      "toolCalls": 4020,
      "fileReads": 365,
      "fileEdits": 270,
      "shellCommands": 2869,
      "tokens": 55961851,
      "costCny": "38.171580131592",
      "date": "2026-12-06",
      "hour": 8
    },
    {
      "inputTokens": 108840637,
      "outputTokens": 2712358,
      "cacheReadTokens": 510245353,
      "cacheWriteTokens": 0,
      "reasoningTokens": 91993,
      "replies": 666,
      "calls": 3560,
      "toolCalls": 4020,
      "fileReads": 365,
      "fileEdits": 270,
      "shellCommands": 2869,
      "tokens": 49743867,
      "costCny": "33.930293450304",
      "date": "2026-12-06",
      "hour": 9
    },
    {
      "inputTokens": 108840637,
      "outputTokens": 2712358,
      "cacheReadTokens": 510245353,
      "cacheWriteTokens": 0,
      "reasoningTokens": 91993,
      "replies": 666,
      "calls": 3560,
      "toolCalls": 4020,
      "fileReads": 365,
      "fileEdits": 270,
      "shellCommands": 2869,
      "tokens": 43525884,
      "costCny": "29.689006769016",
      "date": "2026-12-06",
      "hour": 10
    },
    {
      "inputTokens": 108840637,
      "outputTokens": 2712358,
      "cacheReadTokens": 510245353,
      "cacheWriteTokens": 0,
      "reasoningTokens": 91993,
      "replies": 666,
      "calls": 3560,
      "toolCalls": 4020,
      "fileReads": 365,
      "fileEdits": 270,
      "shellCommands": 2869,
      "tokens": 37307900,
      "costCny": "25.447720087728",
      "date": "2026-12-06",
      "hour": 11
    },
    {
      "inputTokens": 108840637,
      "outputTokens": 2712358,
      "cacheReadTokens": 510245353,
      "cacheWriteTokens": 0,
      "reasoningTokens": 91993,
      "replies": 666,
      "calls": 3560,
      "toolCalls": 4020,
      "fileReads": 365,
      "fileEdits": 270,
      "shellCommands": 2869,
      "tokens": 24871933,
      "costCny": "16.965146725152",
      "date": "2026-12-06",
      "hour": 12
    },
    {
      "inputTokens": 108840637,
      "outputTokens": 2712358,
      "cacheReadTokens": 510245353,
      "cacheWriteTokens": 0,
      "reasoningTokens": 91993,
      "replies": 666,
      "calls": 3560,
      "toolCalls": 4020,
      "fileReads": 365,
      "fileEdits": 270,
      "shellCommands": 2869,
      "tokens": 18653950,
      "costCny": "12.723860043864",
      "date": "2026-12-06",
      "hour": 13
    },
    {
      "inputTokens": 108840637,
      "outputTokens": 2712358,
      "cacheReadTokens": 510245353,
      "cacheWriteTokens": 0,
      "reasoningTokens": 91993,
      "replies": 666,
      "calls": 3560,
      "toolCalls": 4020,
      "fileReads": 365,
      "fileEdits": 270,
      "shellCommands": 2869,
      "tokens": 6217983,
      "costCny": "4.241286681288",
      "date": "2026-12-06",
      "hour": 14
    },
    {
      "inputTokens": 124825916,
      "outputTokens": 2986198,
      "cacheReadTokens": 334985354,
      "cacheWriteTokens": 0,
      "reasoningTokens": 169236,
      "replies": 323,
      "calls": 3468,
      "toolCalls": 3445,
      "fileReads": 290,
      "fileEdits": 242,
      "shellCommands": 2170,
      "tokens": 23139873,
      "costCny": "26.954843196637",
      "date": "2026-12-07",
      "hour": 0
    },
    {
      "inputTokens": 124825916,
      "outputTokens": 2986198,
      "cacheReadTokens": 334985354,
      "cacheWriteTokens": 0,
      "reasoningTokens": 169236,
      "replies": 323,
      "calls": 3468,
      "toolCalls": 3445,
      "fileReads": 290,
      "fileEdits": 242,
      "shellCommands": 2170,
      "tokens": 9255949,
      "costCny": "10.781937278655",
      "date": "2026-12-07",
      "hour": 1
    },
    {
      "inputTokens": 124825916,
      "outputTokens": 2986198,
      "cacheReadTokens": 334985354,
      "cacheWriteTokens": 0,
      "reasoningTokens": 169236,
      "replies": 323,
      "calls": 3468,
      "toolCalls": 3445,
      "fileReads": 290,
      "fileEdits": 242,
      "shellCommands": 2170,
      "tokens": 13883924,
      "costCny": "16.172905917982",
      "date": "2026-12-07",
      "hour": 2
    },
    {
      "inputTokens": 124825916,
      "outputTokens": 2986198,
      "cacheReadTokens": 334985354,
      "cacheWriteTokens": 0,
      "reasoningTokens": 169236,
      "replies": 323,
      "calls": 3468,
      "toolCalls": 3445,
      "fileReads": 290,
      "fileEdits": 242,
      "shellCommands": 2170,
      "tokens": 27767848,
      "costCny": "32.345811835965",
      "date": "2026-12-07",
      "hour": 3
    },
    {
      "inputTokens": 124825916,
      "outputTokens": 2986198,
      "cacheReadTokens": 334985354,
      "cacheWriteTokens": 0,
      "reasoningTokens": 169236,
      "replies": 323,
      "calls": 3468,
      "toolCalls": 3445,
      "fileReads": 290,
      "fileEdits": 242,
      "shellCommands": 2170,
      "tokens": 46279746,
      "costCny": "53.909686393275",
      "date": "2026-12-07",
      "hour": 4
    },
    {
      "inputTokens": 124825916,
      "outputTokens": 2986198,
      "cacheReadTokens": 334985354,
      "cacheWriteTokens": 0,
      "reasoningTokens": 169236,
      "replies": 323,
      "calls": 3468,
      "toolCalls": 3445,
      "fileReads": 290,
      "fileEdits": 242,
      "shellCommands": 2170,
      "tokens": 64791645,
      "costCny": "75.473560950585",
      "date": "2026-12-07",
      "hour": 5
    },
    {
      "inputTokens": 124825916,
      "outputTokens": 2986198,
      "cacheReadTokens": 334985354,
      "cacheWriteTokens": 0,
      "reasoningTokens": 169236,
      "replies": 323,
      "calls": 3468,
      "toolCalls": 3445,
      "fileReads": 290,
      "fileEdits": 242,
      "shellCommands": 2170,
      "tokens": 55535696,
      "costCny": "64.69162367193",
      "date": "2026-12-07",
      "hour": 6
    },
    {
      "inputTokens": 124825916,
      "outputTokens": 2986198,
      "cacheReadTokens": 334985354,
      "cacheWriteTokens": 0,
      "reasoningTokens": 169236,
      "replies": 323,
      "calls": 3468,
      "toolCalls": 3445,
      "fileReads": 290,
      "fileEdits": 242,
      "shellCommands": 2170,
      "tokens": 46279746,
      "costCny": "53.909686393275",
      "date": "2026-12-07",
      "hour": 7
    },
    {
      "inputTokens": 124825916,
      "outputTokens": 2986198,
      "cacheReadTokens": 334985354,
      "cacheWriteTokens": 0,
      "reasoningTokens": 169236,
      "replies": 323,
      "calls": 3468,
      "toolCalls": 3445,
      "fileReads": 290,
      "fileEdits": 242,
      "shellCommands": 2170,
      "tokens": 41651772,
      "costCny": "48.518717753947",
      "date": "2026-12-07",
      "hour": 8
    },
    {
      "inputTokens": 124825916,
      "outputTokens": 2986198,
      "cacheReadTokens": 334985354,
      "cacheWriteTokens": 0,
      "reasoningTokens": 169236,
      "replies": 323,
      "calls": 3468,
      "toolCalls": 3445,
      "fileReads": 290,
      "fileEdits": 242,
      "shellCommands": 2170,
      "tokens": 37023797,
      "costCny": "43.12774911462",
      "date": "2026-12-07",
      "hour": 9
    },
    {
      "inputTokens": 124825916,
      "outputTokens": 2986198,
      "cacheReadTokens": 334985354,
      "cacheWriteTokens": 0,
      "reasoningTokens": 169236,
      "replies": 323,
      "calls": 3468,
      "toolCalls": 3445,
      "fileReads": 290,
      "fileEdits": 242,
      "shellCommands": 2170,
      "tokens": 32395822,
      "costCny": "37.736780475292",
      "date": "2026-12-07",
      "hour": 10
    },
    {
      "inputTokens": 124825916,
      "outputTokens": 2986198,
      "cacheReadTokens": 334985354,
      "cacheWriteTokens": 0,
      "reasoningTokens": 169236,
      "replies": 323,
      "calls": 3468,
      "toolCalls": 3445,
      "fileReads": 290,
      "fileEdits": 242,
      "shellCommands": 2170,
      "tokens": 27767848,
      "costCny": "32.345811835965",
      "date": "2026-12-07",
      "hour": 11
    },
    {
      "inputTokens": 124825916,
      "outputTokens": 2986198,
      "cacheReadTokens": 334985354,
      "cacheWriteTokens": 0,
      "reasoningTokens": 169236,
      "replies": 323,
      "calls": 3468,
      "toolCalls": 3445,
      "fileReads": 290,
      "fileEdits": 242,
      "shellCommands": 2170,
      "tokens": 18511898,
      "costCny": "21.56387455731",
      "date": "2026-12-07",
      "hour": 12
    },
    {
      "inputTokens": 124825916,
      "outputTokens": 2986198,
      "cacheReadTokens": 334985354,
      "cacheWriteTokens": 0,
      "reasoningTokens": 169236,
      "replies": 323,
      "calls": 3468,
      "toolCalls": 3445,
      "fileReads": 290,
      "fileEdits": 242,
      "shellCommands": 2170,
      "tokens": 13883924,
      "costCny": "16.172905917982",
      "date": "2026-12-07",
      "hour": 13
    },
    {
      "inputTokens": 124825916,
      "outputTokens": 2986198,
      "cacheReadTokens": 334985354,
      "cacheWriteTokens": 0,
      "reasoningTokens": 169236,
      "replies": 323,
      "calls": 3468,
      "toolCalls": 3445,
      "fileReads": 290,
      "fileEdits": 242,
      "shellCommands": 2170,
      "tokens": 4627974,
      "costCny": "5.390968639327",
      "date": "2026-12-07",
      "hour": 14
    },
    {
      "inputTokens": 209882031,
      "outputTokens": 2678796,
      "cacheReadTokens": 300916437,
      "cacheWriteTokens": 0,
      "reasoningTokens": 1244,
      "replies": 714,
      "calls": 3540,
      "toolCalls": 4605,
      "fileReads": 351,
      "fileEdits": 225,
      "shellCommands": 3612,
      "tokens": 25673863,
      "costCny": "30.105400443117",
      "date": "2026-12-08",
      "hour": 0
    },
    {
      "inputTokens": 209882031,
      "outputTokens": 2678796,
      "cacheReadTokens": 300916437,
      "cacheWriteTokens": 0,
      "reasoningTokens": 1244,
      "replies": 714,
      "calls": 3540,
      "toolCalls": 4605,
      "fileReads": 351,
      "fileEdits": 225,
      "shellCommands": 3612,
      "tokens": 10269545,
      "costCny": "12.042160177247",
      "date": "2026-12-08",
      "hour": 1
    },
    {
      "inputTokens": 209882031,
      "outputTokens": 2678796,
      "cacheReadTokens": 300916437,
      "cacheWriteTokens": 0,
      "reasoningTokens": 1244,
      "replies": 714,
      "calls": 3540,
      "toolCalls": 4605,
      "fileReads": 351,
      "fileEdits": 225,
      "shellCommands": 3612,
      "tokens": 15404317,
      "costCny": "18.06324026587",
      "date": "2026-12-08",
      "hour": 2
    },
    {
      "inputTokens": 209882031,
      "outputTokens": 2678796,
      "cacheReadTokens": 300916437,
      "cacheWriteTokens": 0,
      "reasoningTokens": 1244,
      "replies": 714,
      "calls": 3540,
      "toolCalls": 4605,
      "fileReads": 351,
      "fileEdits": 225,
      "shellCommands": 3612,
      "tokens": 30808635,
      "costCny": "36.12648053174",
      "date": "2026-12-08",
      "hour": 3
    },
    {
      "inputTokens": 209882031,
      "outputTokens": 2678796,
      "cacheReadTokens": 300916437,
      "cacheWriteTokens": 0,
      "reasoningTokens": 1244,
      "replies": 714,
      "calls": 3540,
      "toolCalls": 4605,
      "fileReads": 351,
      "fileEdits": 225,
      "shellCommands": 3612,
      "tokens": 51347726,
      "costCny": "60.210800886233",
      "date": "2026-12-08",
      "hour": 4
    },
    {
      "inputTokens": 209882031,
      "outputTokens": 2678796,
      "cacheReadTokens": 300916437,
      "cacheWriteTokens": 0,
      "reasoningTokens": 1244,
      "replies": 714,
      "calls": 3540,
      "toolCalls": 4605,
      "fileReads": 351,
      "fileEdits": 225,
      "shellCommands": 3612,
      "tokens": 71886816,
      "costCny": "84.295121240727",
      "date": "2026-12-08",
      "hour": 5
    },
    {
      "inputTokens": 209882031,
      "outputTokens": 2678796,
      "cacheReadTokens": 300916437,
      "cacheWriteTokens": 0,
      "reasoningTokens": 1244,
      "replies": 714,
      "calls": 3540,
      "toolCalls": 4605,
      "fileReads": 351,
      "fileEdits": 225,
      "shellCommands": 3612,
      "tokens": 61617271,
      "costCny": "72.25296106348",
      "date": "2026-12-08",
      "hour": 6
    },
    {
      "inputTokens": 209882031,
      "outputTokens": 2678796,
      "cacheReadTokens": 300916437,
      "cacheWriteTokens": 0,
      "reasoningTokens": 1244,
      "replies": 714,
      "calls": 3540,
      "toolCalls": 4605,
      "fileReads": 351,
      "fileEdits": 225,
      "shellCommands": 3612,
      "tokens": 51347726,
      "costCny": "60.210800886233",
      "date": "2026-12-08",
      "hour": 7
    },
    {
      "inputTokens": 209882031,
      "outputTokens": 2678796,
      "cacheReadTokens": 300916437,
      "cacheWriteTokens": 0,
      "reasoningTokens": 1244,
      "replies": 714,
      "calls": 3540,
      "toolCalls": 4605,
      "fileReads": 351,
      "fileEdits": 225,
      "shellCommands": 3612,
      "tokens": 46212953,
      "costCny": "54.18972079761",
      "date": "2026-12-08",
      "hour": 8
    },
    {
      "inputTokens": 209882031,
      "outputTokens": 2678796,
      "cacheReadTokens": 300916437,
      "cacheWriteTokens": 0,
      "reasoningTokens": 1244,
      "replies": 714,
      "calls": 3540,
      "toolCalls": 4605,
      "fileReads": 351,
      "fileEdits": 225,
      "shellCommands": 3612,
      "tokens": 41078181,
      "costCny": "48.168640708987",
      "date": "2026-12-08",
      "hour": 9
    },
    {
      "inputTokens": 209882031,
      "outputTokens": 2678796,
      "cacheReadTokens": 300916437,
      "cacheWriteTokens": 0,
      "reasoningTokens": 1244,
      "replies": 714,
      "calls": 3540,
      "toolCalls": 4605,
      "fileReads": 351,
      "fileEdits": 225,
      "shellCommands": 3612,
      "tokens": 35943408,
      "costCny": "42.147560620363",
      "date": "2026-12-08",
      "hour": 10
    },
    {
      "inputTokens": 209882031,
      "outputTokens": 2678796,
      "cacheReadTokens": 300916437,
      "cacheWriteTokens": 0,
      "reasoningTokens": 1244,
      "replies": 714,
      "calls": 3540,
      "toolCalls": 4605,
      "fileReads": 351,
      "fileEdits": 225,
      "shellCommands": 3612,
      "tokens": 30808635,
      "costCny": "36.12648053174",
      "date": "2026-12-08",
      "hour": 11
    },
    {
      "inputTokens": 209882031,
      "outputTokens": 2678796,
      "cacheReadTokens": 300916437,
      "cacheWriteTokens": 0,
      "reasoningTokens": 1244,
      "replies": 714,
      "calls": 3540,
      "toolCalls": 4605,
      "fileReads": 351,
      "fileEdits": 225,
      "shellCommands": 3612,
      "tokens": 20539090,
      "costCny": "24.084320354493",
      "date": "2026-12-08",
      "hour": 12
    },
    {
      "inputTokens": 209882031,
      "outputTokens": 2678796,
      "cacheReadTokens": 300916437,
      "cacheWriteTokens": 0,
      "reasoningTokens": 1244,
      "replies": 714,
      "calls": 3540,
      "toolCalls": 4605,
      "fileReads": 351,
      "fileEdits": 225,
      "shellCommands": 3612,
      "tokens": 15404317,
      "costCny": "18.06324026587",
      "date": "2026-12-08",
      "hour": 13
    },
    {
      "inputTokens": 209882031,
      "outputTokens": 2678796,
      "cacheReadTokens": 300916437,
      "cacheWriteTokens": 0,
      "reasoningTokens": 1244,
      "replies": 714,
      "calls": 3540,
      "toolCalls": 4605,
      "fileReads": 351,
      "fileEdits": 225,
      "shellCommands": 3612,
      "tokens": 5134772,
      "costCny": "6.021080088623",
      "date": "2026-12-08",
      "hour": 14
    },
    {
      "inputTokens": 97892669,
      "outputTokens": 1056189,
      "cacheReadTokens": 137089943,
      "cacheWriteTokens": null,
      "reasoningTokens": null,
      "replies": 265,
      "calls": 1646,
      "toolCalls": 2235,
      "fileReads": 57,
      "fileEdits": 91,
      "shellCommands": 1925,
      "tokens": 11801940,
      "costCny": "10.033811317674",
      "date": "2026-12-09",
      "hour": 0
    },
    {
      "inputTokens": 97892669,
      "outputTokens": 1056189,
      "cacheReadTokens": 137089943,
      "cacheWriteTokens": null,
      "reasoningTokens": null,
      "replies": 265,
      "calls": 1646,
      "toolCalls": 2235,
      "fileReads": 57,
      "fileEdits": 91,
      "shellCommands": 1925,
      "tokens": 4720776,
      "costCny": "4.01352452707",
      "date": "2026-12-09",
      "hour": 1
    },
    {
      "inputTokens": 97892669,
      "outputTokens": 1056189,
      "cacheReadTokens": 137089943,
      "cacheWriteTokens": null,
      "reasoningTokens": null,
      "replies": 265,
      "calls": 1646,
      "toolCalls": 2235,
      "fileReads": 57,
      "fileEdits": 91,
      "shellCommands": 1925,
      "tokens": 7081164,
      "costCny": "6.020286790604",
      "date": "2026-12-09",
      "hour": 2
    },
    {
      "inputTokens": 97892669,
      "outputTokens": 1056189,
      "cacheReadTokens": 137089943,
      "cacheWriteTokens": null,
      "reasoningTokens": null,
      "replies": 265,
      "calls": 1646,
      "toolCalls": 2235,
      "fileReads": 57,
      "fileEdits": 91,
      "shellCommands": 1925,
      "tokens": 14162328,
      "costCny": "12.040573581209",
      "date": "2026-12-09",
      "hour": 3
    },
    {
      "inputTokens": 97892669,
      "outputTokens": 1056189,
      "cacheReadTokens": 137089943,
      "cacheWriteTokens": null,
      "reasoningTokens": null,
      "replies": 265,
      "calls": 1646,
      "toolCalls": 2235,
      "fileReads": 57,
      "fileEdits": 91,
      "shellCommands": 1925,
      "tokens": 23603880,
      "costCny": "20.067622635348",
      "date": "2026-12-09",
      "hour": 4
    },
    {
      "inputTokens": 97892669,
      "outputTokens": 1056189,
      "cacheReadTokens": 137089943,
      "cacheWriteTokens": null,
      "reasoningTokens": null,
      "replies": 265,
      "calls": 1646,
      "toolCalls": 2235,
      "fileReads": 57,
      "fileEdits": 91,
      "shellCommands": 1925,
      "tokens": 33045432,
      "costCny": "28.094671689487",
      "date": "2026-12-09",
      "hour": 5
    },
    {
      "inputTokens": 97892669,
      "outputTokens": 1056189,
      "cacheReadTokens": 137089943,
      "cacheWriteTokens": null,
      "reasoningTokens": null,
      "replies": 265,
      "calls": 1646,
      "toolCalls": 2235,
      "fileReads": 57,
      "fileEdits": 91,
      "shellCommands": 1925,
      "tokens": 28324656,
      "costCny": "24.081147162417",
      "date": "2026-12-09",
      "hour": 6
    },
    {
      "inputTokens": 97892669,
      "outputTokens": 1056189,
      "cacheReadTokens": 137089943,
      "cacheWriteTokens": null,
      "reasoningTokens": null,
      "replies": 265,
      "calls": 1646,
      "toolCalls": 2235,
      "fileReads": 57,
      "fileEdits": 91,
      "shellCommands": 1925,
      "tokens": 23603880,
      "costCny": "20.067622635348",
      "date": "2026-12-09",
      "hour": 7
    },
    {
      "inputTokens": 97892669,
      "outputTokens": 1056189,
      "cacheReadTokens": 137089943,
      "cacheWriteTokens": null,
      "reasoningTokens": null,
      "replies": 265,
      "calls": 1646,
      "toolCalls": 2235,
      "fileReads": 57,
      "fileEdits": 91,
      "shellCommands": 1925,
      "tokens": 21243492,
      "costCny": "18.060860371813",
      "date": "2026-12-09",
      "hour": 8
    },
    {
      "inputTokens": 97892669,
      "outputTokens": 1056189,
      "cacheReadTokens": 137089943,
      "cacheWriteTokens": null,
      "reasoningTokens": null,
      "replies": 265,
      "calls": 1646,
      "toolCalls": 2235,
      "fileReads": 57,
      "fileEdits": 91,
      "shellCommands": 1925,
      "tokens": 18883104,
      "costCny": "16.054098108278",
      "date": "2026-12-09",
      "hour": 9
    },
    {
      "inputTokens": 97892669,
      "outputTokens": 1056189,
      "cacheReadTokens": 137089943,
      "cacheWriteTokens": null,
      "reasoningTokens": null,
      "replies": 265,
      "calls": 1646,
      "toolCalls": 2235,
      "fileReads": 57,
      "fileEdits": 91,
      "shellCommands": 1925,
      "tokens": 16522716,
      "costCny": "14.047335844743",
      "date": "2026-12-09",
      "hour": 10
    },
    {
      "inputTokens": 97892669,
      "outputTokens": 1056189,
      "cacheReadTokens": 137089943,
      "cacheWriteTokens": null,
      "reasoningTokens": null,
      "replies": 265,
      "calls": 1646,
      "toolCalls": 2235,
      "fileReads": 57,
      "fileEdits": 91,
      "shellCommands": 1925,
      "tokens": 14162328,
      "costCny": "12.040573581209",
      "date": "2026-12-09",
      "hour": 11
    },
    {
      "inputTokens": 97892669,
      "outputTokens": 1056189,
      "cacheReadTokens": 137089943,
      "cacheWriteTokens": null,
      "reasoningTokens": null,
      "replies": 265,
      "calls": 1646,
      "toolCalls": 2235,
      "fileReads": 57,
      "fileEdits": 91,
      "shellCommands": 1925,
      "tokens": 9441552,
      "costCny": "8.027049054139",
      "date": "2026-12-09",
      "hour": 12
    },
    {
      "inputTokens": 97892669,
      "outputTokens": 1056189,
      "cacheReadTokens": 137089943,
      "cacheWriteTokens": null,
      "reasoningTokens": null,
      "replies": 265,
      "calls": 1646,
      "toolCalls": 2235,
      "fileReads": 57,
      "fileEdits": 91,
      "shellCommands": 1925,
      "tokens": 7081164,
      "costCny": "6.020286790604",
      "date": "2026-12-09",
      "hour": 13
    },
    {
      "inputTokens": 97892669,
      "outputTokens": 1056189,
      "cacheReadTokens": 137089943,
      "cacheWriteTokens": null,
      "reasoningTokens": null,
      "replies": 265,
      "calls": 1646,
      "toolCalls": 2235,
      "fileReads": 57,
      "fileEdits": 91,
      "shellCommands": 1925,
      "tokens": 2360388,
      "costCny": "2.006762263535",
      "date": "2026-12-09",
      "hour": 14
    },
    {
      "inputTokens": 276304328,
      "outputTokens": 1202236,
      "cacheReadTokens": 61950144,
      "cacheWriteTokens": null,
      "reasoningTokens": null,
      "replies": 376,
      "calls": 1555,
      "toolCalls": 2683,
      "fileReads": 394,
      "fileEdits": 210,
      "shellCommands": 1432,
      "tokens": 16972835,
      "costCny": "39.775935002276",
      "date": "2026-12-10",
      "hour": 0
    },
    {
      "inputTokens": 276304328,
      "outputTokens": 1202236,
      "cacheReadTokens": 61950144,
      "cacheWriteTokens": null,
      "reasoningTokens": null,
      "replies": 376,
      "calls": 1555,
      "toolCalls": 2683,
      "fileReads": 394,
      "fileEdits": 210,
      "shellCommands": 1432,
      "tokens": 6789134,
      "costCny": "15.91037400091",
      "date": "2026-12-10",
      "hour": 1
    },
    {
      "inputTokens": 276304328,
      "outputTokens": 1202236,
      "cacheReadTokens": 61950144,
      "cacheWriteTokens": null,
      "reasoningTokens": null,
      "replies": 376,
      "calls": 1555,
      "toolCalls": 2683,
      "fileReads": 394,
      "fileEdits": 210,
      "shellCommands": 1432,
      "tokens": 10183701,
      "costCny": "23.865561001366",
      "date": "2026-12-10",
      "hour": 2
    },
    {
      "inputTokens": 276304328,
      "outputTokens": 1202236,
      "cacheReadTokens": 61950144,
      "cacheWriteTokens": null,
      "reasoningTokens": null,
      "replies": 376,
      "calls": 1555,
      "toolCalls": 2683,
      "fileReads": 394,
      "fileEdits": 210,
      "shellCommands": 1432,
      "tokens": 20367402,
      "costCny": "47.731122002731",
      "date": "2026-12-10",
      "hour": 3
    },
    {
      "inputTokens": 276304328,
      "outputTokens": 1202236,
      "cacheReadTokens": 61950144,
      "cacheWriteTokens": null,
      "reasoningTokens": null,
      "replies": 376,
      "calls": 1555,
      "toolCalls": 2683,
      "fileReads": 394,
      "fileEdits": 210,
      "shellCommands": 1432,
      "tokens": 33945670,
      "costCny": "79.551870004552",
      "date": "2026-12-10",
      "hour": 4
    },
    {
      "inputTokens": 276304328,
      "outputTokens": 1202236,
      "cacheReadTokens": 61950144,
      "cacheWriteTokens": null,
      "reasoningTokens": null,
      "replies": 376,
      "calls": 1555,
      "toolCalls": 2683,
      "fileReads": 394,
      "fileEdits": 210,
      "shellCommands": 1432,
      "tokens": 47523939,
      "costCny": "111.372618006373",
      "date": "2026-12-10",
      "hour": 5
    },
    {
      "inputTokens": 276304328,
      "outputTokens": 1202236,
      "cacheReadTokens": 61950144,
      "cacheWriteTokens": null,
      "reasoningTokens": null,
      "replies": 376,
      "calls": 1555,
      "toolCalls": 2683,
      "fileReads": 394,
      "fileEdits": 210,
      "shellCommands": 1432,
      "tokens": 40734804,
      "costCny": "95.462244005462",
      "date": "2026-12-10",
      "hour": 6
    },
    {
      "inputTokens": 276304328,
      "outputTokens": 1202236,
      "cacheReadTokens": 61950144,
      "cacheWriteTokens": null,
      "reasoningTokens": null,
      "replies": 376,
      "calls": 1555,
      "toolCalls": 2683,
      "fileReads": 394,
      "fileEdits": 210,
      "shellCommands": 1432,
      "tokens": 33945670,
      "costCny": "79.551870004552",
      "date": "2026-12-10",
      "hour": 7
    },
    {
      "inputTokens": 276304328,
      "outputTokens": 1202236,
      "cacheReadTokens": 61950144,
      "cacheWriteTokens": null,
      "reasoningTokens": null,
      "replies": 376,
      "calls": 1555,
      "toolCalls": 2683,
      "fileReads": 394,
      "fileEdits": 210,
      "shellCommands": 1432,
      "tokens": 30551103,
      "costCny": "71.596683004097",
      "date": "2026-12-10",
      "hour": 8
    },
    {
      "inputTokens": 276304328,
      "outputTokens": 1202236,
      "cacheReadTokens": 61950144,
      "cacheWriteTokens": null,
      "reasoningTokens": null,
      "replies": 376,
      "calls": 1555,
      "toolCalls": 2683,
      "fileReads": 394,
      "fileEdits": 210,
      "shellCommands": 1432,
      "tokens": 27156536,
      "costCny": "63.641496003642",
      "date": "2026-12-10",
      "hour": 9
    },
    {
      "inputTokens": 276304328,
      "outputTokens": 1202236,
      "cacheReadTokens": 61950144,
      "cacheWriteTokens": null,
      "reasoningTokens": null,
      "replies": 376,
      "calls": 1555,
      "toolCalls": 2683,
      "fileReads": 394,
      "fileEdits": 210,
      "shellCommands": 1432,
      "tokens": 23761969,
      "costCny": "55.686309003186",
      "date": "2026-12-10",
      "hour": 10
    },
    {
      "inputTokens": 276304328,
      "outputTokens": 1202236,
      "cacheReadTokens": 61950144,
      "cacheWriteTokens": null,
      "reasoningTokens": null,
      "replies": 376,
      "calls": 1555,
      "toolCalls": 2683,
      "fileReads": 394,
      "fileEdits": 210,
      "shellCommands": 1432,
      "tokens": 20367402,
      "costCny": "47.731122002731",
      "date": "2026-12-10",
      "hour": 11
    },
    {
      "inputTokens": 276304328,
      "outputTokens": 1202236,
      "cacheReadTokens": 61950144,
      "cacheWriteTokens": null,
      "reasoningTokens": null,
      "replies": 376,
      "calls": 1555,
      "toolCalls": 2683,
      "fileReads": 394,
      "fileEdits": 210,
      "shellCommands": 1432,
      "tokens": 13578268,
      "costCny": "31.820748001821",
      "date": "2026-12-10",
      "hour": 12
    },
    {
      "inputTokens": 276304328,
      "outputTokens": 1202236,
      "cacheReadTokens": 61950144,
      "cacheWriteTokens": null,
      "reasoningTokens": null,
      "replies": 376,
      "calls": 1555,
      "toolCalls": 2683,
      "fileReads": 394,
      "fileEdits": 210,
      "shellCommands": 1432,
      "tokens": 10183701,
      "costCny": "23.865561001366",
      "date": "2026-12-10",
      "hour": 13
    },
    {
      "inputTokens": 276304328,
      "outputTokens": 1202236,
      "cacheReadTokens": 61950144,
      "cacheWriteTokens": null,
      "reasoningTokens": null,
      "replies": 376,
      "calls": 1555,
      "toolCalls": 2683,
      "fileReads": 394,
      "fileEdits": 210,
      "shellCommands": 1432,
      "tokens": 3394567,
      "costCny": "7.955187000455",
      "date": "2026-12-10",
      "hour": 14
    }
  ],
  // Hand-added for the day-precision usage the Server now reports separately.
  "dayOnly": [
    {
      "inputTokens": 5123456,
      "outputTokens": 123456,
      "cacheReadTokens": 789012,
      "cacheWriteTokens": 0,
      "reasoningTokens": null,
      "replies": 12,
      "calls": 48,
      "toolCalls": 31,
      "fileReads": 4,
      "fileEdits": 2,
      "shellCommands": 9,
      "tokens": 6035924,
      "costCny": "8.4125",
      "date": "2026-12-09"
    },
    {
      "inputTokens": 9012345,
      "outputTokens": 234567,
      "cacheReadTokens": 1234567,
      "cacheWriteTokens": null,
      "reasoningTokens": null,
      "replies": 21,
      "calls": 77,
      "toolCalls": 52,
      "fileReads": 6,
      "fileEdits": 3,
      "shellCommands": 14,
      "tokens": 10481479,
      "costCny": "14.7321",
      "date": "2026-12-10"
    }
  ],
} as const

export const USAGE_SETTINGS = {
  "display": {
    "timeZone": "Asia/Shanghai",
    "sidebarLayout": "icons",
    "widgets": [
      {
        "key": "today",
        "enabled": true
      },
      {
        "key": "models",
        "enabled": true
      },
      {
        "key": "peak",
        "enabled": true
      }
    ],
    "composer": true,
    "turnCost": true,
    "reminders": {
      "enabled": true,
      "minutesBefore": 10,
      "popup": true,
      "notification": true,
      "position": "top-right"
    }
  },
  "prices": [
    {
      "model": "DeepSeek-V4-Flash-Official",
      "versions": [
        {
          "id": "1b194bd5-e85c-427b-87b5-2577077124b5",
          "effectiveAt": "2026-12-10T04:46:38.463153Z",
          "rates": {
            "input": "1.000000",
            "output": "4.000000",
            "cacheRead": "0.020000",
            "cacheWrite": "0.000000"
          },
          "peak": null
        }
      ]
    },
    {
      "model": "MiniMax-M3.1-Flash",
      "versions": [
        {
          "id": "496d377f-c5c0-4905-b5f8-c0f9619b2e82",
          "effectiveAt": "2026-12-10T04:46:12.158857Z",
          "rates": {
            "input": "1.002833",
            "output": "4.011330",
            "cacheRead": "0.100283",
            "cacheWrite": "1.002833"
          },
          "peak": null
        }
      ]
    },
    {
      "model": "claude-opus-5-5-high",
      "versions": [
        {
          "id": "d664dfb0-58f5-409f-b8a6-8826d7dbc80d",
          "effectiveAt": "2026-12-10T04:46:11.820502Z",
          "rates": {
            "input": "26.742200",
            "output": "133.711000",
            "cacheRead": "1.337110",
            "cacheWrite": "33.427750"
          },
          "peak": null
        }
      ]
    },
    {
      "model": "claude-opus-5-5-medium",
      "versions": [
        {
          "id": "c6c1c687-c7a2-4b49-9fb6-27b175da88b3",
          "effectiveAt": "2026-12-10T04:46:11.888719Z",
          "rates": {
            "input": "26.742200",
            "output": "133.711000",
            "cacheRead": "1.337110",
            "cacheWrite": "33.427750"
          },
          "peak": null
        }
      ]
    },
    {
      "model": "claude-opus-5.5",
      "versions": [
        {
          "id": "28238884-c319-48bf-b414-92217264ed7f",
          "effectiveAt": "2026-12-10T04:46:11.797124Z",
          "rates": {
            "input": "26.742200",
            "output": "133.711000",
            "cacheRead": "1.337110",
            "cacheWrite": "33.427750"
          },
          "peak": null
        }
      ]
    },
    {
      "model": "deepseek-v4.1-flash",
      "versions": [
        {
          "id": "220ff0bb-4643-4e24-ae8d-122af03a2d1b",
          "effectiveAt": "2026-12-10T04:46:23.385483Z",
          "rates": {
            "input": "1.000000",
            "output": "4.000000",
            "cacheRead": "0.020000",
            "cacheWrite": "0.000000"
          },
          "peak": {
            "rates": {
              "input": "2.000000",
              "output": "8.000000",
              "cacheRead": "0.040000",
              "cacheWrite": "0.000000"
            },
            "timeZone": "Asia/Shanghai",
            "windows": [
              {
                "weekdays": [
                  0,
                  1,
                  2,
                  3,
                  4
                ],
                "startMinute": 540,
                "endMinute": 720
              },
              {
                "weekdays": [
                  0,
                  1,
                  2,
                  3,
                  4
                ],
                "startMinute": 840,
                "endMinute": 1080
              }
            ]
          }
        }
      ]
    },
    {
      "model": "deepseek-v4.1-flash-1017",
      "versions": [
        {
          "id": "77546405-d457-45ee-ba43-b1c6a3d7e34e",
          "effectiveAt": "2026-12-10T04:46:34.846561Z",
          "rates": {
            "input": "1.000000",
            "output": "4.000000",
            "cacheRead": "0.020000",
            "cacheWrite": "0.000000"
          },
          "peak": {
            "rates": {
              "input": "2.000000",
              "output": "8.000000",
              "cacheRead": "0.040000",
              "cacheWrite": "0.000000"
            },
            "timeZone": "Asia/Shanghai",
            "windows": [
              {
                "weekdays": [
                  0,
                  1,
                  2,
                  3,
                  4
                ],
                "startMinute": 540,
                "endMinute": 720
              },
              {
                "weekdays": [
                  0,
                  1,
                  2,
                  3,
                  4
                ],
                "startMinute": 840,
                "endMinute": 1080
              }
            ]
          }
        }
      ]
    },
    {
      "model": "deepseek-v4.1-flash-free",
      "versions": [
        {
          "id": "f20c9755-e716-40e5-b0f5-f76606c863ee",
          "effectiveAt": "2026-12-10T04:46:38.429909Z",
          "rates": {
            "input": "0.000000",
            "output": "0.000000",
            "cacheRead": "0.000000",
            "cacheWrite": "0.000000"
          },
          "peak": null
        }
      ]
    },
    {
      "model": "gemini-3.5-flash-lite",
      "versions": [
        {
          "id": "f7ad533c-dc7c-4107-af5c-6c00d4070f06",
          "effectiveAt": "2026-12-10T04:46:11.783333Z",
          "rates": {
            "input": "2.005665",
            "output": "16.713875",
            "cacheRead": "0.200567",
            "cacheWrite": "2.005665"
          },
          "peak": null
        }
      ]
    },
    {
      "model": "gemini-4-carbon-high",
      "versions": [
        {
          "id": "8a6b7ad8-9e18-4f3c-be52-8449449a78c1",
          "effectiveAt": "2026-12-10T04:46:11.765451Z",
          "rates": {
            "input": "26.742200",
            "output": "133.711000",
            "cacheRead": "1.337110",
            "cacheWrite": "26.742200"
          },
          "peak": null
        }
      ]
    },
    {
      "model": "gemini-4-hydrogen-high",
      "versions": [
        {
          "id": "f3153a6b-ea2d-472f-aacd-04bc07c954b1",
          "effectiveAt": "2026-12-10T04:46:11.662570Z",
          "rates": {
            "input": "10.028325",
            "output": "50.141625",
            "cacheRead": "0.501416",
            "cacheWrite": "10.028325"
          },
          "peak": null
        }
      ]
    },
    {
      "model": "gemini-4-hydrogen-low",
      "versions": [
        {
          "id": "b708dbc6-88da-4a44-aa8b-81ad7e4c1a09",
          "effectiveAt": "2026-12-10T04:46:11.717991Z",
          "rates": {
            "input": "10.028325",
            "output": "50.141625",
            "cacheRead": "0.501416",
            "cacheWrite": "10.028325"
          },
          "peak": null
        }
      ]
    },
    {
      "model": "gemini-4-hydrogen-medium",
      "versions": [
        {
          "id": "09153416-052a-4831-8399-f4649f86f133",
          "effectiveAt": "2026-12-10T04:46:11.681828Z",
          "rates": {
            "input": "10.028325",
            "output": "50.141625",
            "cacheRead": "0.501416",
            "cacheWrite": "10.028325"
          },
          "peak": null
        }
      ]
    },
    {
      "model": "gemini-4-hydrogen-tiered-high",
      "versions": [
        {
          "id": "d0625a6f-72ed-45b5-84de-ccd319a55fb2",
          "effectiveAt": "2026-12-10T04:46:11.736732Z",
          "rates": {
            "input": "10.028325",
            "output": "50.141625",
            "cacheRead": "0.501416",
            "cacheWrite": "10.028325"
          },
          "peak": null
        }
      ]
    },
    {
      "model": "gemini-4-neon",
      "versions": [
        {
          "id": "014e274b-cb1e-4b28-808b-66178e80c42e",
          "effectiveAt": "2026-12-10T04:46:10.028033Z",
          "rates": {
            "input": "20.056650",
            "output": "100.283250",
            "cacheRead": "1.002833",
            "cacheWrite": "20.056650"
          },
          "peak": null
        }
      ]
    },
    {
      "model": "gemini-4-neon-high",
      "versions": [
        {
          "id": "88f9030e-b748-449d-80e2-cec9d56bac04",
          "effectiveAt": "2026-12-10T04:46:10.044739Z",
          "rates": {
            "input": "20.056650",
            "output": "100.283250",
            "cacheRead": "1.002833",
            "cacheWrite": "20.056650"
          },
          "peak": null
        }
      ]
    },
    {
      "model": "gemini-4-neon-xhigh",
      "versions": [
        {
          "id": "00b5fe6b-8ab0-4b7c-962a-80df3b7f6174",
          "effectiveAt": "2026-12-10T04:46:11.621346Z",
          "rates": {
            "input": "20.056650",
            "output": "100.283250",
            "cacheRead": "1.002833",
            "cacheWrite": "20.056650"
          },
          "peak": null
        }
      ]
    },
    {
      "model": "gpt-5.6-luna",
      "versions": [
        {
          "id": "444d9867-432b-4008-b351-7a2096ba11e1",
          "effectiveAt": "2026-12-10T04:46:10.001407Z",
          "rates": {
            "input": "1.337110",
            "output": "8.022660",
            "cacheRead": "0.133711",
            "cacheWrite": "1.671388"
          },
          "peak": null
        }
      ]
    },
    {
      "model": "gpt-5.6-sol",
      "versions": [
        {
          "id": "f46090c3-8d8f-41e7-a75c-f958b729cc63",
          "effectiveAt": "2026-12-10T04:46:09.965010Z",
          "rates": {
            "input": "33.427750",
            "output": "200.566500",
            "cacheRead": "3.342775",
            "cacheWrite": "41.784688"
          },
          "peak": null
        }
      ]
    },
    {
      "model": "gpt-6.2-astra",
      "versions": [
        {
          "id": "6488c05f-2179-4c6b-8fb9-b5fe7746b576",
          "effectiveAt": "2026-12-10T04:46:09.914793Z",
          "rates": {
            "input": "53.484400",
            "output": "267.422000",
            "cacheRead": "2.674220",
            "cacheWrite": "66.855500"
          },
          "peak": null
        }
      ]
    },
    {
      "model": "gpt-6.2-sol",
      "versions": [
        {
          "id": "5b2812ce-f7de-4e22-bbd1-03aaf40f8e0e",
          "effectiveAt": "2026-12-10T04:46:02.215643Z",
          "rates": {
            "input": "13.371100",
            "output": "66.855500",
            "cacheRead": "0.668555",
            "cacheWrite": "16.713875"
          },
          "peak": null
        }
      ]
    },
    {
      "model": "hy4-flash-free",
      "versions": [
        {
          "id": "7f59fd35-8636-424d-b9d3-40b510b295c3",
          "effectiveAt": "2026-12-10T04:46:38.521050Z",
          "rates": {
            "input": "0.000000",
            "output": "0.000000",
            "cacheRead": "0.000000",
            "cacheWrite": "0.000000"
          },
          "peak": null
        }
      ]
    },
    {
      "model": "hy4std",
      "versions": [
        {
          "id": "fc0c67aa-e7d2-4886-b9d3-65762b3f4355",
          "effectiveAt": "2026-12-10T04:46:38.409580Z",
          "rates": {
            "input": "6.000000",
            "output": "18.000000",
            "cacheRead": "0.300000",
            "cacheWrite": "0.000000"
          },
          "peak": null
        }
      ]
    },
    {
      "model": "minimax-m4",
      "versions": [
        {
          "id": "1d59d364-2be0-4d09-b4f9-6d2c130aa052",
          "effectiveAt": "2026-12-10T04:46:11.902020Z",
          "rates": {
            "input": "5.348440",
            "output": "20.725205",
            "cacheRead": "0.334278",
            "cacheWrite": "5.348440"
          },
          "peak": null
        }
      ]
    },
    {
      "model": "minimaxai/minimax-m3.1-flash",
      "versions": [
        {
          "id": "c18f34da-a21c-4805-a9ee-16dc9f974181",
          "effectiveAt": "2026-12-10T04:46:12.253576Z",
          "rates": {
            "input": "1.002833",
            "output": "4.011330",
            "cacheRead": "0.100283",
            "cacheWrite": "1.002833"
          },
          "peak": null
        }
      ]
    },
    {
      "model": "moonshotai/kimi-k3.1-pro",
      "versions": [
        {
          "id": "c5353755-2e89-49aa-86b5-ad11fd9aeef6",
          "effectiveAt": "2026-12-10T04:46:12.268951Z",
          "rates": {
            "input": "13.371100",
            "output": "66.855500",
            "cacheRead": "1.337110",
            "cacheWrite": "13.371100"
          },
          "peak": null
        }
      ]
    },
    {
      "model": "sn-deepseek-v4-1-flash-1017",
      "versions": [
        {
          "id": "dac61f67-802a-46f7-8dc1-63d501fcc6c9",
          "effectiveAt": "2026-12-10T04:46:38.330743Z",
          "rates": {
            "input": "1.000000",
            "output": "4.000000",
            "cacheRead": "0.020000",
            "cacheWrite": "0.000000"
          },
          "peak": {
            "rates": {
              "input": "2.000000",
              "output": "8.000000",
              "cacheRead": "0.040000",
              "cacheWrite": "0.000000"
            },
            "timeZone": "Asia/Shanghai",
            "windows": [
              {
                "weekdays": [
                  0,
                  1,
                  2,
                  3,
                  4
                ],
                "startMinute": 540,
                "endMinute": 720
              },
              {
                "weekdays": [
                  0,
                  1,
                  2,
                  3,
                  4
                ],
                "startMinute": 840,
                "endMinute": 1080
              }
            ]
          }
        }
      ]
    },
    {
      "model": "sn-qwen4-max",
      "versions": [
        {
          "id": "2d0b5dc7-08be-4d2a-9465-ab6a950e4eb9",
          "effectiveAt": "2026-12-10T04:46:12.326749Z",
          "rates": {
            "input": "10.028325",
            "output": "30.084975",
            "cacheRead": "0.501416",
            "cacheWrite": "12.535406"
          },
          "peak": null
        }
      ]
    }
  ],
  "channels": [
    {
      "key": "apigoto",
      "deleted": false,
      "group": null
    },
    {
      "key": "codearts",
      "deleted": false,
      "group": null
    },
    {
      "key": "cow",
      "deleted": false,
      "group": null
    },
    {
      "key": "cube",
      "deleted": false,
      "group": null
    },
    {
      "key": "google",
      "deleted": false,
      "group": null
    },
    {
      "key": "minimax",
      "deleted": false,
      "group": null
    },
    {
      "key": "openai",
      "deleted": false,
      "group": null
    },
    {
      "key": "our-free-model",
      "deleted": false,
      "group": null
    },
    {
      "key": "raccoon",
      "deleted": false,
      "group": null
    },
    {
      "key": "tapi",
      "deleted": false,
      "group": null
    },
    {
      "key": "totokens",
      "deleted": false,
      "group": null
    },
    {
      "key": "trae",
      "deleted": false,
      "group": null
    },
    {
      "key": "ttapi",
      "deleted": false,
      "group": null
    },
    {
      "key": "workbuddy",
      "deleted": false,
      "group": null
    },
    {
      "key": "workbuddy-global",
      "deleted": false,
      "group": null
    }
  ],
  "groups": []
} as const
