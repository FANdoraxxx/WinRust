constexpr GUID manager={0xbcbb9860,0xc012,0x4ad7,{0xa9,0x38,0x6e,0x33,0x7a,0xe6,0xab,0xa5}};
constexpr GUID immersive={0xc2f03a33,0x21f5,0x47fa,{0xb4,0xbb,0x15,0x63,0x62,0xa2,0xf2,0x39}};
constexpr GUID views={0x1841c6d7,0x4f9d,0x42c0,{0xaf,0x41,0x87,0x47,0x53,0x8f,0x10,0xe5}};
HRESULT checkViews(){
    IServiceProvider* provider=nullptr;
    auto hr=CoCreateInstance(immersive,nullptr,CLSCTX_LOCAL_SERVER,IID_PPV_ARGS(&provider));
    report("immersive provider",hr);
    if(FAILED(hr)||!provider)return FAILED(hr)?hr:E_POINTER;
    IUnknown* list=nullptr;
    hr=provider->QueryService(views,views,(void**)&list);
    if(SUCCEEDED(hr)&&!list)hr=E_NOINTERFACE;
    report("application view collection",hr);
    if(list)list->Release();
    provider->Release();
    return hr;
}
#include "MediaViewLab.h"
